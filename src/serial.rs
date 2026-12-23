// serial COM1

use crate::cpu::{inb, insb, outb, outsb};
use core::sync::atomic::{AtomicBool, Ordering::Relaxed};

const COM1: u16 = 0x3F8;
const DATA_READY: u8 = 0x01;
const TRANSMIT_EMPTY: u8 = 0x20;
/// the chip buffers this much
const FIFO: usize = 16;
/// and has an interrupt for us when so many came in, or when nothing follows
pub const MANY: usize = 8;
const HAS_MANY: u8 = 0x04;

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
        outb(COM1 + 2, 0x87); // fifo, MANY is 8
        outb(COM1 + 4, 0x0B); // rts/dsr, out2 lets interrupts through
    }
    PRESENT.store(true, Relaxed);
}

pub fn present() -> bool {
    PRESENT.load(Relaxed)
}

/// do received bytes cause irq 4? if not they stay in the chip, and when that is
/// full the other end has to wait, at least if it is a virtual one
pub fn listen(on: bool) {
    if present() {
        unsafe { outb(COM1 + 1, on as u8) };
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

/// what came in, to be called after an interrupt until nothing is left
pub fn read(buf: &mut [u8; MANY]) -> &[u8] {
    unsafe {
        let len = if !present() {
            0
        } else if inb(COM1 + 2) & 0x0F == HAS_MANY {
            MANY
        } else {
            (inb(COM1 + 5) & DATA_READY) as usize
        };
        insb(COM1, &mut buf[..len]);
        &buf[..len]
    }
}
