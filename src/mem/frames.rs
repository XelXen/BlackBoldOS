// physical memory, in blocks of 2^order pages. a block can only be joined with
// its buddy, the block it was once split from: their addresses differ in one bit

use super::PAGE;
use crate::limine::Entry;
use crate::lock::IrqLock;
use core::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// largest block is 2^(ORDERS - 1) pages, 32 MiB
const ORDERS: usize = 14;
const NONE: u32 = u32::MAX;
/// programs can't have the last 8 MiB, the kernel needs some to clean up after them
const RESERVE: usize = 2048;

struct Buddy {
    /// page number of the first free block of each order
    free: [u32; ORDERS],
    /// per page: order + 1 if a free block starts here, else 0
    state: &'static mut [u8],
    free_pages: usize,
    total_pages: usize,
}

/// free blocks of one order form a list, stored in the blocks themselves
#[repr(C)]
struct Link {
    next: u32,
    prev: u32,
}

static BUDDY: IrqLock<Buddy> =
    IrqLock::new(Buddy { free: [NONE; ORDERS], state: &mut [], free_pages: 0, total_pages: 0 });

static DIRECT_MAP: AtomicU64 = AtomicU64::new(0);

/// where the kernel sees a physical address
pub fn virt(phys: u64) -> *mut u8 {
    (DIRECT_MAP.load(Relaxed) + phys) as *mut u8
}

/// the other way, for memory from the heap or from alloc()
pub fn phys(virt: *const u8) -> u64 {
    virt as u64 - DIRECT_MAP.load(Relaxed)
}

fn link(page: u32) -> *mut Link {
    virt(page as u64 * PAGE as u64) as *mut Link
}

impl Buddy {
    fn push(&mut self, page: u32, order: usize) {
        let next = self.free[order];
        unsafe {
            link(page).write(Link { next, prev: NONE });
            if next != NONE {
                (*link(next)).prev = page;
            }
        }
        self.free[order] = page;
        self.state[page as usize] = order as u8 + 1;
    }

    fn remove(&mut self, page: u32, order: usize) {
        let Link { next, prev } = unsafe { link(page).read() };
        unsafe {
            if next != NONE {
                (*link(next)).prev = prev;
            }
            if prev != NONE {
                (*link(prev)).next = next;
            } else {
                self.free[order] = next;
            }
        }
        self.state[page as usize] = 0;
    }

    fn alloc(&mut self, order: usize) -> Option<u32> {
        let from = (order..ORDERS).find(|&o| self.free[o] != NONE)?;
        let page = self.free[from];
        self.remove(page, from);
        // keep the lower half until it has the right size
        for o in (order..from).rev() {
            self.push(page + (1 << o), o);
        }
        self.free_pages -= 1 << order;
        Some(page)
    }

    fn free(&mut self, mut page: u32, mut order: usize) {
        assert!(self.state[page as usize] == 0, "memory freed twice");
        self.free_pages += 1 << order;
        while order + 1 < ORDERS {
            let buddy = page ^ 1 << order;
            if self.state.get(buddy as usize) != Some(&(order as u8 + 1)) {
                break;
            }
            self.remove(buddy, order);
            page = page.min(buddy);
            order += 1;
        }
        self.push(page, order);
    }
}

pub fn init(direct_map: u64, entries: &[&Entry]) {
    DIRECT_MAP.store(direct_map, Relaxed);
    // whole pages of usable memory. the first MiB is left alone, firmware likes to scribble there
    let usable = |e: &&&Entry| e.kind == 0;
    let pages = |e: &&Entry| {
        let from = e.base.div_ceil(PAGE as u64).max(256);
        (from, ((e.base + e.length) / PAGE as u64).max(from))
    };
    let end = entries.iter().filter(usable).map(|e| pages(e).1).max().unwrap_or(0);
    let state_pages = end.div_ceil(PAGE as u64);
    let home = entries.iter().filter(usable).map(pages).find(|(from, to)| to - from >= state_pages);
    let (home, _) = home.expect("no room for the page list");

    let mut buddy = BUDDY.lock();
    unsafe {
        let state = virt(home * PAGE as u64);
        state.write_bytes(0, end as usize);
        buddy.state = core::slice::from_raw_parts_mut(state, end as usize);
    }
    for (mut from, to) in entries.iter().filter(usable).map(pages) {
        if from == home {
            from += state_pages;
        }
        buddy.total_pages += (to - from) as usize;
        while from < to {
            // the largest block that starts here and fits
            let order = (from.trailing_zeros()).min((to - from).ilog2()).min(ORDERS as u32 - 1);
            buddy.free(from as u32, order as usize);
            from += 1 << order;
        }
    }
}

/// physical address of 2^order pages with old garbage in them
pub fn alloc(order: usize) -> Option<u64> {
    if order >= ORDERS {
        return None;
    }
    BUDDY.lock().alloc(order).map(|page| page as u64 * PAGE as u64)
}

pub fn free(addr: u64, order: usize) {
    BUDDY.lock().free((addr / PAGE as u64) as u32, order);
}

/// one page of zeros
pub fn alloc_zeroed() -> Option<u64> {
    let page = alloc(0)?;
    unsafe { virt(page).write_bytes(0, PAGE) };
    Some(page)
}

/// one page of zeros for a program, or None when memory gets tight
pub fn alloc_for_program() -> Option<u64> {
    if BUDDY.lock().free_pages < RESERVE {
        None
    } else {
        alloc_zeroed()
    }
}

/// (free, total) pages
pub fn stats() -> (usize, usize) {
    let buddy = BUDDY.lock();
    (buddy.free_pages, buddy.total_pages)
}

/// smallest order with room for this many bytes
pub fn order_for(bytes: usize) -> usize {
    bytes.div_ceil(PAGE).next_power_of_two().trailing_zeros() as usize
}
