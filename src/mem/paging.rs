// page tables. limine already made good ones: all memory in one direct map, and
// the kernel with code read-only and data not executable. we keep them and add a
// window of our own for devices and stacks

use super::{frames, PAGE};
use crate::cpu;
use crate::lock::Lock;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU64, Ordering::Relaxed};

pub const PRESENT: u64 = 1;
pub const WRITE: u64 = 1 << 1;
pub const USER: u64 = 1 << 2;
/// both together: every access goes straight to the device
const UNCACHED: u64 = 1 << 3 | 1 << 4;
const LARGE: u64 = 1 << 7;
pub const NO_EXEC: u64 = 1 << 63;
pub const ADDRESS: u64 = 0x000F_FFFF_FFFF_F000;

/// kernel stacks, the page below stays empty to catch overflows
const STACK_PAGES: u64 = 16;

struct Window {
    /// next unused address. they are never taken back, there are 512 GiB of them
    next: u64,
    old_stacks: Vec<u64>,
}

static KERNEL_ROOT: AtomicU64 = AtomicU64::new(0);

/// page tables without any program in them
pub fn kernel_root() -> u64 {
    KERNEL_ROOT.load(Relaxed)
}

static WINDOW: Lock<Window> = Lock::new(Window { next: 0, old_stacks: Vec::new() });

pub fn table(phys: u64) -> &'static mut [u64; 512] {
    unsafe { &mut *(frames::virt(phys & ADDRESS) as *mut [u64; 512]) }
}

/// index into the table of this level, 3 is the top one
fn index(addr: u64, level: u32) -> usize {
    (addr >> (12 + 9 * level) & 511) as usize
}

pub fn init() {
    // the window gets its top level entry now. every program copies the upper half
    // of the top table, so what we put below later shows up in all of them
    let root = cpu::cr3() & ADDRESS;
    KERNEL_ROOT.store(root, Relaxed);
    let top = table(root);
    let slot = (256..511).rev().find(|&i| top[i] == 0).expect("no room for the kernel window");
    top[slot] = frames::alloc_zeroed().expect("no memory") | PRESENT | WRITE;
    WINDOW.lock().next = 0xFFFF_0000_0000_0000 | (slot as u64) << 39;
}

/// the entry that maps this address. missing tables are made if `create` is set
pub fn entry(root: u64, addr: u64, create: bool) -> Option<&'static mut u64> {
    let mut at = root;
    for level in (1..=3).rev() {
        let e = &mut table(at)[index(addr, level)];
        if *e & PRESENT == 0 {
            if !create {
                return None;
            }
            *e = frames::alloc_zeroed()? | PRESENT | WRITE | (if addr >> 63 == 0 { USER } else { 0 });
        }
        if *e & LARGE != 0 {
            return None;
        }
        at = *e;
    }
    Some(&mut table(at)[index(addr, 0)])
}

/// physical address behind a kernel address, None if there is nothing
pub fn translate(addr: u64) -> Option<u64> {
    let mut at = cpu::cr3();
    for level in (0..=3).rev() {
        let e = table(at)[index(addr, level)];
        if e & PRESENT == 0 {
            return None;
        }
        if level == 0 || e & LARGE != 0 {
            let inside = (1u64 << (12 + 9 * level)) - 1;
            return Some(e & ADDRESS & !inside | addr & inside);
        }
        at = e;
    }
    None
}

fn mapped(addr: u64) -> bool {
    translate(addr).is_some()
}

fn map(addr: u64, phys: u64, flags: u64) {
    let e = entry(kernel_root(), addr, true).expect("no memory for page tables");
    *e = phys | flags | PRESENT;
}

fn map_window(phys: u64, len: u64, flags: u64) -> *mut u8 {
    let offset = phys % PAGE as u64;
    let pages = (offset + len).div_ceil(PAGE as u64);
    let mut window = WINDOW.lock();
    let start = window.next;
    window.next += pages * PAGE as u64;
    for i in 0..pages {
        let at = i * PAGE as u64;
        map(start + at, (phys - offset) + at, flags | WRITE | NO_EXEC);
    }
    (start + offset) as *mut u8
}

/// make the registers of a device visible
pub fn map_device(phys: u64, len: u64) -> *mut u8 {
    map_window(phys, len, UNCACHED)
}

/// look at physical memory that may or may not be in the direct map, like firmware tables
pub fn view(phys: u64, len: u64) -> *const u8 {
    let direct = frames::virt(phys);
    let (first, last) = (direct as u64, direct as u64 + len.max(1) - 1);
    if (first & !0xFFF..=last).step_by(PAGE).all(mapped) {
        direct
    } else {
        map_window(phys, len, 0)
    }
}

/// top of a fresh kernel stack
pub fn new_stack() -> Option<u64> {
    let mut window = WINDOW.lock();
    if let Some(top) = window.old_stacks.pop() {
        return Some(top);
    }
    let bottom = window.next + PAGE as u64;
    let top = bottom + STACK_PAGES * PAGE as u64;
    window.next = top;
    for addr in (bottom..top).step_by(PAGE) {
        map(addr, frames::alloc_zeroed()?, WRITE | NO_EXEC);
    }
    Some(top)
}

pub fn free_stack(top: u64) {
    WINDOW.lock().old_stacks.push(top);
}

/// is this the empty page below one of our stacks?
pub fn is_stack_guard(addr: u64) -> bool {
    let window = unsafe { WINDOW.force() };
    addr >> 39 == window.next >> 39 && !mapped(addr)
}
