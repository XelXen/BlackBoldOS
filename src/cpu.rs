// the instructions rust has no words for

use core::arch::{asm, x86_64};

pub unsafe fn outb(port: u16, value: u8) {
    asm!("out dx, al", in("dx") port, in("al") value, options(nomem, nostack, preserves_flags));
}

pub unsafe fn inb(port: u16) -> u8 {
    let value: u8;
    asm!("in al, dx", out("al") value, in("dx") port, options(nomem, nostack, preserves_flags));
    value
}

/// the same port for every byte
pub unsafe fn outsb(port: u16, bytes: &[u8]) {
    asm!(
        "rep outsb",
        in("dx") port,
        inout("rsi") bytes.as_ptr() => _,
        inout("rcx") bytes.len() => _,
        options(readonly, nostack, preserves_flags)
    );
}

/// fills the buffer from one port
pub unsafe fn insb(port: u16, buf: &mut [u8]) {
    asm!("rep insb", in("dx") port, inout("rdi") buf.as_mut_ptr() => _, inout("rcx") buf.len() => _, options(nostack, preserves_flags));
}

pub unsafe fn outw(port: u16, value: u16) {
    asm!("out dx, ax", in("dx") port, in("ax") value, options(nomem, nostack, preserves_flags));
}

pub unsafe fn inw(port: u16) -> u16 {
    let value: u16;
    asm!("in ax, dx", out("ax") value, in("dx") port, options(nomem, nostack, preserves_flags));
    value
}

pub unsafe fn outl(port: u16, value: u32) {
    asm!("out dx, eax", in("dx") port, in("eax") value, options(nomem, nostack, preserves_flags));
}

pub unsafe fn inl(port: u16) -> u32 {
    let value: u32;
    asm!("in eax, dx", out("eax") value, in("dx") port, options(nomem, nostack, preserves_flags));
    value
}

pub unsafe fn rdmsr(reg: u32) -> u64 {
    let (low, high): (u32, u32);
    asm!("rdmsr", in("ecx") reg, out("eax") low, out("edx") high, options(nomem, nostack, preserves_flags));
    (high as u64) << 32 | low as u64
}

pub unsafe fn wrmsr(reg: u32, value: u64) {
    asm!("wrmsr", in("ecx") reg, in("eax") value as u32, in("edx") (value >> 32) as u32, options(nostack, preserves_flags));
}

pub fn tsc() -> u64 {
    unsafe { x86_64::_rdtsc() }
}

pub fn cr2() -> u64 {
    let value;
    unsafe { asm!("mov {}, cr2", out(reg) value, options(nomem, nostack, preserves_flags)) };
    value
}

pub fn cr3() -> u64 {
    let value;
    unsafe { asm!("mov {}, cr3", out(reg) value, options(nomem, nostack, preserves_flags)) };
    value
}

/// switch to other page tables
pub unsafe fn set_cr3(value: u64) {
    asm!("mov cr3, {}", in(reg) value, options(nostack, preserves_flags));
}

/// forget what the cpu remembers about the page at this address
pub fn invalidate(addr: u64) {
    unsafe { asm!("invlpg [{}]", in(reg) addr, options(nostack, preserves_flags)) };
}

pub fn interrupts_on() -> bool {
    let flags: u64;
    unsafe { asm!("pushfq", "pop {}", out(reg) flags, options(preserves_flags)) };
    flags & 0x200 != 0
}

pub fn set_interrupts(on: bool) {
    if on {
        unsafe { asm!("sti", options(nostack)) };
    } else {
        unsafe { asm!("cli", options(nostack)) };
    }
}

/// turn interrupts on and sleep until one comes. nothing can slip in between
/// the two, sti only takes effect after the instruction that follows it
pub fn sleep() {
    unsafe { asm!("sti", "hlt", options(nostack)) };
}

pub fn stop() -> ! {
    loop {
        unsafe { asm!("cli", "hlt", options(nostack)) };
    }
}

/// something random: from the cpu if it can, else from the lowest clock bits
pub fn random() -> u64 {
    if x86_64::__cpuid(1).ecx & 1 << 30 != 0 {
        for _ in 0..10 {
            let (value, ok): (u64, u8);
            unsafe {
                asm!("rdrand {}", "setc {}", out(reg) value, out(reg_byte) ok, options(nomem, nostack))
            };
            if ok != 0 {
                return value;
            }
        }
    }
    let mut z = tsc().wrapping_mul(0x9E37_79B9_7F4A_7C15);
    z = (z ^ z >> 30).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ z >> 27).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ z >> 31
}

pub fn init() {
    let mut cr0: u64;
    let mut cr4: u64;
    unsafe {
        asm!("mov {}, cr0", out(reg) cr0);
        asm!("mov {}, cr4", out(reg) cr4);
        // programs may use sse, and read-only means read-only for the kernel too
        cr0 = cr0 & !(1 << 2 | 1 << 3) | 1 << 1 | 1 << 5 | 1 << 16;
        cr4 |= 1 << 9 | 1 << 10;
        // the kernel never runs or touches memory of programs by accident, it always
        // goes through the direct map. let the cpu enforce that where it can
        if x86_64::__cpuid(0).eax >= 7 {
            let features = x86_64::__cpuid_count(7, 0);
            if features.ebx & 1 << 7 != 0 {
                cr4 |= 1 << 20; // smep
            }
            if features.ebx & 1 << 20 != 0 {
                cr4 |= 1 << 21; // smap
            }
            if features.ecx & 1 << 2 != 0 {
                cr4 |= 1 << 11; // umip
            }
        }
        asm!("mov cr0, {}", in(reg) cr0);
        asm!("mov cr4, {}", in(reg) cr4);
        const EFER: u32 = 0xC000_0080;
        wrmsr(EFER, rdmsr(EFER) | 1 << 11); // no-execute pages
    }
}
