// what time is it

use crate::cpu::{self, inb, outb};
use crate::{apic, limine};
use core::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// timer interrupts per second
pub const HZ: u32 = 250;

static START: AtomicU64 = AtomicU64::new(0);
/// nanoseconds per cpu clock, as a 32.32 fixed point number
static SCALE: AtomicU64 = AtomicU64::new(0);
/// unix time at boot in milliseconds
static BOOT: AtomicU64 = AtomicU64::new(0);

pub fn init() {
    let hz = limine::TSC.get().map(|t| t.hz).filter(|hz| *hz > 0).unwrap_or_else(measure);
    START.store(cpu::tsc(), Relaxed);
    SCALE.store((1_000_000_000u128 << 32).div_ceil(hz as u128) as u64, Relaxed);
    if let Some(date) = limine::DATE.get() {
        BOOT.store(date.unix.max(0) as u64 * 1000, Relaxed);
    }
    log!("time: cpu clock runs at {} MHz", hz / 1_000_000);
}

/// how fast does the cpu clock run? compare it with 10 ms of the old timer chip
fn measure() -> u64 {
    const COUNT: u16 = 11932;
    unsafe {
        outb(0x61, inb(0x61) & !2 | 1);
        outb(0x43, 0xB0);
        outb(0x42, COUNT as u8);
        outb(0x42, (COUNT >> 8) as u8);
        let start = cpu::tsc();
        while inb(0x61) & 0x20 == 0 {}
        (cpu::tsc() - start) * 100
    }
}

/// nanoseconds since boot
pub fn now() -> u64 {
    let clocks = cpu::tsc().saturating_sub(START.load(Relaxed));
    ((clocks as u128 * SCALE.load(Relaxed) as u128) >> 32) as u64
}

pub fn unix_ms() -> u64 {
    BOOT.load(Relaxed) + now() / 1_000_000
}

/// wait without giving the cpu away, for hardware that needs a moment
pub fn spin_ms(ms: u64) {
    let end = now() + ms * 1_000_000;
    while now() < end {
        core::hint::spin_loop();
    }
}

pub fn start_ticking() {
    apic::start_timer(HZ);
}

/// from the timer interrupt. waking up the cpu is all it has to do
pub fn tick() {}
