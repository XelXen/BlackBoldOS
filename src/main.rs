#![no_std]
#![no_main]
#![allow(dead_code)] // a few things wait for the programs that will use them

extern crate alloc;

#[macro_use]
mod log;
mod acpi;
mod ahci;
mod apic;
mod cpu;
mod disk;
mod gdt;
mod idt;
mod keyboard;
mod limine;
mod lock;
mod mem;
mod pci;
mod screen;
mod serial;
mod shell;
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
    shell::run()
}

/// sleep until `ready` says yes
pub fn wait(ready: impl Fn() -> bool) -> Option<()> {
    loop {
        tty::refresh();
        disk::refresh();
        if tty::INTERRUPT.swap(false, Relaxed) {
            return None;
        }
        cpu::set_interrupts(false);
        if ready() {
            cpu::set_interrupts(true);
            return Some(());
        }
        cpu::sleep();
    }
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
