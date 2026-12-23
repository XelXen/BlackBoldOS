#![no_std]
#![no_main]

extern crate alloc;

#[macro_use]
mod log;
mod acpi;
mod ahci;
mod apic;
mod cpu;
mod disk;
mod elf;
mod files;
mod gdt;
mod idt;
mod keyboard;
mod limine;
mod lock;
mod mem;
mod pci;
mod process;
mod screen;
mod serial;
mod shell;
mod syscall;
mod time;
mod tty;

use core::panic::PanicInfo;
use core::sync::atomic::{AtomicBool, Ordering::Relaxed};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// limine jumps here, on a stack that it made
#[no_mangle]
unsafe extern "C" fn _start() -> ! {
    serial::init();
    cpu::init();
    gdt::init();
    idt::init();
    mem::init();
    // from here on running out of stack is noticed
    let stack = mem::paging::new_stack().expect("no memory for a stack");
    core::arch::asm!("mov rsp, {}", "xor ebp, ebp", "call {}", in(reg) stack, sym main, options(noreturn))
}

extern "C" fn main() -> ! {
    time::init();
    println!("\x1b[1mBlackBoldOS\x1b[0m v{VERSION}");
    println!("boot ok");
    println!("idt ok");
    if !limine::supported() {
        println!("limine: this bootloader is older than we'd like");
    }
    if let Some(loader) = limine::BOOTLOADER.get() {
        let (name, version) = loader.name();
        log!("started by {name} {version}");
    }
    let (free, _) = mem::frames::stats();
    println!("memory ok, {} MiB free", free * mem::PAGE / (1024 * 1024));
    screen::init();
    acpi::init();
    apic::init();
    keyboard::init();
    apic::route(4, idt::SERIAL);
    serial::enable_irq();
    time::start_ticking();
    cpu::set_interrupts(true);
    disk::init();
    tty::init();
    syscall::init();
    process::run()
}

/// small things that have to happen now and then. called when no program is running
/// and the kernel is not in the middle of something
fn housekeeping() {
    let front = tty::foreground();
    if front != 0 && tty::INTERRUPT.swap(false, Relaxed) {
        process::interrupt(front);
    }
    if tty::END.swap(false, Relaxed) {
        process::end_group(front);
    }
    tty::refresh();
    disk::refresh();
}

#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
    static AGAIN: AtomicBool = AtomicBool::new(false);
    cpu::set_interrupts(false);
    if !AGAIN.swap(true, Relaxed) {
        // no locks here, whoever holds them won't come back
        let text = alloc::format!("PANIC: {info}\n");
        serial::write(b"\r\n");
        serial::write(text.replace('\n', "\r\n").as_bytes());
        screen::panic(&text);
    }
    cpu::stop()
}
