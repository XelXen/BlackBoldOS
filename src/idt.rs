// interrupts and exceptions. all 256 vectors go through the same code, which
// saves the registers and calls trap()

use crate::mem::paging;
use crate::{apic, cpu, gdt, keyboard, process, serial, syscall, tty};
use core::arch::{asm, global_asm};

pub const TIMER: u8 = 0x20;
pub const KEYBOARD: u8 = 0x21;
pub const SERIAL: u8 = 0x24;
pub const SPURIOUS: u8 = 0xFF;

/// everything the interrupted code had in its registers, as pushed on the stack
#[repr(C)]
#[derive(Clone, Default)]
pub struct Frame {
    pub r15: u64,
    pub r14: u64,
    pub r13: u64,
    pub r12: u64,
    pub r11: u64,
    pub r10: u64,
    pub r9: u64,
    pub r8: u64,
    pub rbp: u64,
    pub rdi: u64,
    pub rsi: u64,
    pub rdx: u64,
    pub rcx: u64,
    pub rbx: u64,
    pub rax: u64,
    /// address in the stub, tells us the vector. 0 for a syscall
    pub stub: u64,
    pub error: u64,
    pub rip: u64,
    pub cs: u64,
    pub flags: u64,
    pub rsp: u64,
    pub ss: u64,
}

// one 16 byte stub per vector. the cpu pushes an error code only for some, the
// others push a zero. the call leaves the stub's address on the stack
global_asm!(
    ".balign 16",
    ".global trap_stubs",
    "trap_stubs:",
    ".set vector, 0",
    ".rept 256",
    ".balign 16",
    ".if !(vector == 8 || (vector >= 10 && vector <= 14) || vector == 17 || vector == 21 || vector == 29 || vector == 30)",
    "push 0",
    ".endif",
    "call trap_common",
    ".set vector, vector + 1",
    ".endr",
    // programs come in here with the syscall instruction. it changes nothing but
    // rcx and r11, so the rest of what an interrupt would push has to be done by hand
    ".global syscall_entry",
    "syscall_entry:",
    "mov [rip + {program_stack}], rsp",
    "mov rsp, [rip + {kernel_stack}]",
    "push {user_data}",
    "push qword ptr [rip + {program_stack}]",
    "push r11",
    "push {user_code}",
    "push rcx",
    "push 0",
    "push 0",
    ".balign 16",
    "trap_common:",
    "push rax",
    "push rbx",
    "push rcx",
    "push rdx",
    "push rsi",
    "push rdi",
    "push rbp",
    "push r8",
    "push r9",
    "push r10",
    "push r11",
    "push r12",
    "push r13",
    "push r14",
    "push r15",
    "cld",
    "mov rdi, rsp",
    "call {trap}",
    ".global trap_return",
    "trap_return:",
    "pop r15",
    "pop r14",
    "pop r13",
    "pop r12",
    "pop r11",
    "pop r10",
    "pop r9",
    "pop r8",
    "pop rbp",
    "pop rdi",
    "pop rsi",
    "pop rdx",
    "pop rcx",
    "pop rbx",
    "pop rax",
    "add rsp, 16",
    "iretq",
    trap = sym trap,
    program_stack = sym PROGRAM_STACK,
    kernel_stack = sym KERNEL_STACK,
    user_data = const gdt::USER_DATA,
    user_code = const gdt::USER_CODE,
);

/// where syscalls continue, set for each program before it runs
pub static mut KERNEL_STACK: u64 = 0;
static mut PROGRAM_STACK: u64 = 0;

extern "C" {
    static trap_stubs: u8;
    pub fn trap_return();
    pub fn syscall_entry();
}

#[repr(C, packed)]
struct Pointer {
    limit: u16,
    base: *const [u64; 2],
}

static mut IDT: [[u64; 2]; 256] = [[0; 2]; 256];

pub fn init() {
    let stubs = &raw const trap_stubs as u64;
    for vector in 0..256u64 {
        let addr = stubs + vector * 16;
        let ist = match vector {
            2 => gdt::IST_NMI,
            8 => gdt::IST_DOUBLE_FAULT,
            18 => gdt::IST_MACHINE_CHECK,
            _ => 0,
        };
        let low = (addr & 0xFFFF) | (gdt::KERNEL_CODE as u64) << 16 | (ist as u64) << 32;
        let kind = 0x8E; // present, interrupt gate: no other interrupts until we allow them
        unsafe { IDT[vector as usize] = [low | kind << 40 | (addr >> 16 & 0xFFFF) << 48, addr >> 32] };
    }
    let pointer =
        Pointer { limit: (size_of::<[[u64; 2]; 256]>() - 1) as u16, base: &raw const IDT as *const _ };
    unsafe {
        asm!("lidt [{}]", in(reg) &pointer);
        // comes back if all of this is right
        asm!("int3");
    }
}

impl Frame {
    fn vector(&self) -> u8 {
        ((self.stub - &raw const trap_stubs as u64) / 16) as u8
    }

    pub fn is_user(&self) -> bool {
        self.cs & 3 == 3
    }
}

extern "C" fn trap(frame: &mut Frame) {
    if frame.stub == 0 {
        cpu::set_interrupts(true);
        syscall::handle(frame);
        process::check_end();
        cpu::set_interrupts(false);
        process::end_of_call();
        return;
    }
    match frame.vector() {
        3 if !frame.is_user() => {}
        TIMER => {
            apic::done();
            process::tick(frame.is_user());
        }
        KEYBOARD => {
            keyboard::interrupt();
            apic::done();
        }
        SERIAL => {
            while let Some(b) = serial::read() {
                tty::serial_input(b);
            }
            apic::done();
        }
        SPURIOUS => {}
        2 | 8 | 18 => exception(frame.vector(), frame),
        vector @ 0..32 if frame.is_user() => process::exception(vector, frame),
        vector @ 0..32 => exception(vector, frame),
        vector => {
            log!("unexpected interrupt {vector:#x}");
            apic::done();
        }
    }
    if frame.is_user() {
        process::check_end();
    }
}

fn exception(vector: u8, frame: &Frame) {
    let addr = cpu::cr2();
    if vector == 8 && paging::is_stack_guard(addr) {
        panic!("the kernel ran out of stack\n{}", Registers(frame));
    }
    panic!("{} in the kernel\n{}", describe(vector, frame, addr), Registers(frame));
}

pub fn describe(vector: u8, frame: &Frame, addr: u64) -> alloc::string::String {
    use alloc::format;
    let what = match vector {
        0 => "division by zero",
        1 => "debug trap",
        2 => "nmi",
        3 => "breakpoint",
        6 => "invalid instruction",
        8 => "double fault",
        12 => "stack fault",
        13 => "general protection fault",
        14 => {
            let how = match frame.error {
                e if e & 16 != 0 => "running code",
                e if e & 2 != 0 => "writing",
                _ => "reading",
            };
            return format!("bad memory access, {how} at {addr:#x}");
        }
        16 | 19 => "floating point error",
        17 => "misaligned memory access",
        18 => "machine check",
        _ => return format!("exception {vector}"),
    };
    what.into()
}

pub struct Registers<'a>(pub &'a Frame);

impl core::fmt::Display for Registers<'_> {
    fn fmt(&self, out: &mut core::fmt::Formatter) -> core::fmt::Result {
        let f = self.0;
        writeln!(out, "rip {:016x}  rsp {:016x}  flags {:08x}  error {:x}", f.rip, f.rsp, f.flags, f.error)?;
        for row in [
            [("rax", f.rax), ("rbx", f.rbx), ("rcx", f.rcx), ("rdx", f.rdx)],
            [("rsi", f.rsi), ("rdi", f.rdi), ("rbp", f.rbp), ("r8 ", f.r8)],
            [("r9 ", f.r9), ("r10", f.r10), ("r11", f.r11), ("r12", f.r12)],
            [("r13", f.r13), ("r14", f.r14), ("r15", f.r15), ("cr3", cpu::cr3())],
        ] {
            for (name, value) in row {
                write!(out, "{name} {value:016x}  ")?;
            }
            writeln!(out)?;
        }
        Ok(())
    }
}
