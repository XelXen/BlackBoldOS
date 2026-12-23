// interrupt controllers: the ioapic collects them from devices, the local apic
// delivers them to the cpu and has a timer

use crate::cpu::{outb, rdmsr, wrmsr};
use crate::mem::paging;
use crate::{acpi, idt, time};
use core::ptr::null_mut;
use core::sync::atomic::{AtomicPtr, Ordering::Relaxed};

const BASE: u32 = 0x1B;
const ID: u32 = 0x20;
const PRIORITY: u32 = 0x80;
const DONE: u32 = 0xB0;
const SPURIOUS: u32 = 0xF0;
const TIMER: u32 = 0x320;
const TIMER_START: u32 = 0x380;
const TIMER_NOW: u32 = 0x390;
const TIMER_DIVIDE: u32 = 0x3E0;

/// null means x2apic: the same registers, but as msrs
static REGISTERS: AtomicPtr<u8> = AtomicPtr::new(null_mut());

fn read(reg: u32) -> u32 {
    let base = REGISTERS.load(Relaxed);
    unsafe {
        if base.is_null() {
            rdmsr(0x800 + (reg >> 4)) as u32
        } else {
            (base.add(reg as usize) as *const u32).read_volatile()
        }
    }
}

fn write(reg: u32, value: u32) {
    let base = REGISTERS.load(Relaxed);
    unsafe {
        if base.is_null() {
            wrmsr(0x800 + (reg >> 4), value as u64);
        } else {
            (base.add(reg as usize) as *mut u32).write_volatile(value);
        }
    }
}

/// this interrupt is handled, the next one may come
pub fn done() {
    write(DONE, 0);
}

pub fn init() {
    unsafe {
        // silence the interrupt controllers from 1981
        outb(0x21, 0xFF);
        outb(0xA1, 0xFF);
        let base = rdmsr(BASE);
        if base & 1 << 10 == 0 {
            wrmsr(BASE, base | 1 << 11);
            REGISTERS.store(paging::map_device(base & paging::ADDRESS, 4096), Relaxed);
        }
    }
    write(PRIORITY, 0);
    write(SPURIOUS, 1 << 8 | idt::SPURIOUS as u32);
}

/// send an old-style irq (1 keyboard, 4 serial) to this vector
pub fn route(irq: u8, vector: u8) {
    let id = if REGISTERS.load(Relaxed).is_null() { read(ID) } else { read(ID) >> 24 };
    acpi::with(|m| {
        let (number, flags) = m.overrides.iter().find(|o| o.0 == irq).map_or((irq as u32, 0), |o| (o.1, o.2));
        let Some((addr, first)) =
            m.ioapics.iter().filter(|(_, first)| *first <= number).max_by_key(|(_, f)| *f)
        else {
            println!("apic: nobody handles irq {irq}");
            return;
        };
        let low = vector as u32
            | if flags & 3 == 3 { 1 << 13 } else { 0 } // active low
            | if flags >> 2 & 3 == 3 { 1 << 15 } else { 0 }; // level triggered
        let registers = paging::map_device(*addr as u64, 32) as *mut u32;
        let set = |reg: u32, value: u32| unsafe {
            registers.write_volatile(reg);
            registers.add(4).write_volatile(value);
        };
        let line = 0x10 + (number - first) * 2;
        set(line + 1, id << 24);
        set(line, low);
    });
}

/// interrupt `hz` times per second from now on
pub fn start_timer(hz: u32) {
    write(TIMER_DIVIDE, 0b0011); // count at 1/16 of the bus clock
    write(TIMER, 1 << 16 | idt::TIMER as u32); // masked, just to measure how fast that is
    write(TIMER_START, u32::MAX);
    time::spin_ms(10);
    let per_second = (u32::MAX - read(TIMER_NOW)) * 100;
    write(TIMER, 1 << 17 | idt::TIMER as u32); // periodic
    write(TIMER_START, (per_second / hz).max(1));
}
