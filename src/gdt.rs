// gdt - starts like limine's so old selectors stay valid, then what programs need

use core::arch::asm;
use core::mem::size_of;

pub const KERNEL_CODE: u16 = 0x28;
pub const KERNEL_DATA: u16 = 0x30;
/// data before code, the syscall instruction wants it that way. 3 = ring 3
pub const USER_DATA: u16 = 0x38 | 3;
pub const USER_CODE: u16 = 0x40 | 3;
const TSS_SELECTOR: u16 = 0x48;

/// stacks for the exceptions that can't trust the current one, see Tss::ist
pub const IST_DOUBLE_FAULT: u8 = 1;
pub const IST_NMI: u8 = 2;
pub const IST_MACHINE_CHECK: u8 = 3;

#[repr(C, packed)]
struct Tss {
    reserved0: u32,
    /// where the stack goes when an interrupt hits a running program
    rsp0: u64,
    rsp1: u64,
    rsp2: u64,
    reserved1: u64,
    ist: [u64; 7],
    reserved2: u64,
    reserved3: u16,
    iomap: u16,
}

#[repr(C, packed)]
struct Pointer {
    limit: u16,
    base: *const u64,
}

static mut TSS: Tss = Tss {
    reserved0: 0,
    rsp0: 0,
    rsp1: 0,
    rsp2: 0,
    reserved1: 0,
    ist: [0; 7],
    reserved2: 0,
    reserved3: 0,
    iomap: size_of::<Tss>() as u16,
};

const STACK: usize = 16 * 1024;
#[repr(align(16))]
struct Stacks([[u8; STACK]; 3]);
static mut STACKS: Stacks = Stacks([[0; STACK]; 3]);

static mut GDT: [u64; 11] = [
    0,
    0x0000_9A00_0000_FFFF, // 16-bit code
    0x0000_9200_0000_FFFF, // 16-bit data
    0x00CF_9A00_0000_FFFF, // 32-bit code
    0x00CF_9200_0000_FFFF, // 32-bit data
    0x00AF_9A00_0000_FFFF, // 0x28 64-bit code
    0x00CF_9200_0000_FFFF, // 0x30 64-bit data
    0x00CF_F200_0000_FFFF, // 0x38 the same for programs
    0x00AF_FA00_0000_FFFF, // 0x40
    0,                     // 0x48 tss, filled in below
    0,
];

pub fn init() {
    unsafe {
        for i in 0..3 {
            TSS.ist[i] = &raw const STACKS.0[i] as u64 + STACK as u64;
        }
        let base = &raw const TSS as u64;
        let limit = size_of::<Tss>() as u64 - 1;
        GDT[9] = limit | (base & 0xFF_FFFF) << 16 | 0x89 << 40 | (base >> 24 & 0xFF) << 56;
        GDT[10] = base >> 32;
        let pointer =
            Pointer { limit: (size_of::<[u64; 11]>() - 1) as u16, base: &raw const GDT as *const u64 };
        asm!("lgdt [{}]", in(reg) &pointer);
        asm!(
            "mov ds, {0:x}",
            "mov es, {0:x}",
            "mov ss, {0:x}",
            "mov fs, {1:x}",
            "mov gs, {1:x}",
            in(reg) KERNEL_DATA,
            in(reg) 0u16,
        );
        // cs too, a far return is the way to do it
        asm!(
            "push {}",
            "lea {tmp}, [rip + 2f]",
            "push {tmp}",
            "retfq",
            "2:",
            in(reg) KERNEL_CODE as u64,
            tmp = out(reg) _,
        );
        asm!("ltr {:x}", in(reg) TSS_SELECTOR);
    }
}

/// the kernel stack for interrupts and syscalls of the program that runs next
pub fn set_kernel_stack(top: u64) {
    unsafe { TSS.rsp0 = top };
}
