// serial COM1

use crate::cpu::{inb, outb, outsb};
use core::sync::atomic::{AtomicBool, Ordering::Relaxed};

const COM1: u16 = 0x3F8;
const DATA_READY: u8 = 0x01;
const TRANSMIT_EMPTY: u8 = 0x20;
/// the chip buffers this much
const FIFO: usize = 16;

static PRESENT: AtomicBool = AtomicBool::new(false);

pub fn init() {
    unsafe {
        // the scratch register keeps what you write into it, if there is one
        outb(COM1 + 7, 0xA5);
        if inb(COM1 + 7) != 0xA5 {
            return;
        }
        outb(COM1 + 1, 0x00); // disable interrupts
        outb(COM1 + 3, 0x80); // enable DLAB
        outb(COM1, 0x01); // divisor 1 = 115200
        outb(COM1 + 1, 0x00);
        outb(COM1 + 3, 0x03); // 8n1
        outb(COM1 + 2, 0x07); // fifo, interrupt at the first byte
        outb(COM1 + 4, 0x0B); // rts/dsr, out2 lets interrupts through
    }
    PRESENT.store(true, Relaxed);
}

pub fn present() -> bool {
    PRESENT.load(Relaxed)
}

/// from now on received bytes cause irq 4
pub fn enable_irq() {
    if present() {
        unsafe { outb(COM1 + 1, 0x01) };
    }
}

pub fn write(bytes: &[u8]) {
    if !present() {
        return;
    }
    for part in bytes.chunks(FIFO) {
        let mut patience = 1_000_000;
        while unsafe { inb(COM1 + 5) } & TRANSMIT_EMPTY == 0 {
            patience -= 1;
            if patience == 0 {
                PRESENT.store(false, Relaxed); // stuck, better mute than frozen
                return;
            }
        }
        // one instruction for all of them. a virtual machine stops for each one
        unsafe { outsb(COM1, part) };
    }
}

/// next received byte, if there is one
pub fn read() -> Option<u8> {
    unsafe {
        if !present() || inb(COM1 + 5) & DATA_READY == 0 {
            return None;
        }
        Some(inb(COM1))
    }
}
