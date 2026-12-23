// print!, println! and log!. everything is also kept in memory for /proc/log

use crate::lock::IrqLock;
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::{self, Write};

const SIZE: usize = 32 * 1024;

struct Ring {
    bytes: [u8; SIZE],
    written: usize,
}

static RING: IrqLock<Ring> = IrqLock::new(Ring { bytes: [0; SIZE], written: 0 });

/// to the console and the log
#[macro_export]
macro_rules! print {
    ($($arg:tt)*) => { $crate::log::print(true, format_args!($($arg)*)) };
}

#[macro_export]
macro_rules! println {
    () => { $crate::print!("\n") };
    ($($arg:tt)*) => { $crate::print!("{}\n", format_args!($($arg)*)) };
}

/// only to the log, so that it doesn't land in the middle of a running editor
#[macro_export]
macro_rules! log {
    ($($arg:tt)*) => { $crate::log::print(false, format_args!("{}\n", format_args!($($arg)*))) };
}

struct Out {
    console: bool,
}

impl Write for Out {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        keep(s.as_bytes());
        if self.console {
            crate::tty::write(s.as_bytes());
        }
        Ok(())
    }
}

pub fn print(console: bool, args: fmt::Arguments) {
    let _ = Out { console }.write_fmt(args);
}

fn keep(bytes: &[u8]) {
    let mut ring = RING.lock();
    for b in bytes {
        let at = ring.written % SIZE;
        ring.bytes[at] = *b;
        ring.written += 1;
    }
}

pub fn text() -> String {
    let ring = RING.lock();
    let start = ring.written.saturating_sub(SIZE);
    let bytes: Vec<u8> = (start..ring.written).map(|i| ring.bytes[i % SIZE]).collect();
    String::from_utf8_lossy(&bytes).into_owned()
}
