// the console: keyboard and serial line in, screen and serial line out. both
// ends show the same thing

use crate::lock::{IrqLock, Lock};
use crate::process::{self, wait};
use crate::{screen, serial, time};
use abi::Error;
use alloc::format;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};

const INPUT: usize = 4096;

struct Ring {
    bytes: [u8; INPUT],
    read: usize,
    written: usize,
}

/// keys that nobody has read yet
static RING: IrqLock<Ring> = IrqLock::new(Ring { bytes: [0; INPUT], read: 0, written: 0 });

/// raw: programs get every key as it is. otherwise whole lines, edited here
static RAW: AtomicBool = AtomicBool::new(false);

/// ctrl-c was pressed and somebody should be told
pub static INTERRUPT: AtomicBool = AtomicBool::new(false);

/// ctrl-\, ends the program in front even if it wants every key for itself
pub static END: AtomicBool = AtomicBool::new(false);

// ---- output ----

pub fn write(bytes: &[u8]) {
    // terminals want \r\n, programs only write \n
    let mut out = [0u8; 512];
    for part in bytes.chunks(out.len() / 2) {
        let mut len = 0;
        for &b in part {
            if b == b'\n' {
                out[len] = b'\r';
                len += 1;
            }
            out[len] = b;
            len += 1;
        }
        serial::write(&out[..len]);
        screen::write(&out[..len]);
    }
}

// ---- input, from interrupts ----

pub fn input(bytes: &[u8]) {
    let mut ring = RING.lock();
    for b in bytes {
        if *b == 3 && !RAW.load(Relaxed) {
            INTERRUPT.store(true, Relaxed);
            ring.read = ring.written; // what was typed before it doesn't count anymore
        } else if *b == 0x1C {
            END.store(true, Relaxed);
        } else if ring.written - ring.read < INPUT {
            let at = ring.written % INPUT;
            ring.bytes[at] = *b;
            ring.written += 1;
        }
    }
}

/// asking the terminal at the other end of the serial line for its size: send the
/// cursor far away, then ask where it ended up. "ESC [ rows ; cols R" comes back
struct Question {
    /// don't hold back input any longer than this
    until: u64,
    answer: [u8; 12],
    len: usize,
    size: Option<(usize, usize)>,
}

static QUESTION: IrqLock<Question> = IrqLock::new(Question { until: 0, answer: [0; 12], len: 0, size: None });

fn ask_size() {
    if serial::present() {
        QUESTION.lock().until = time::now() + 1_000_000_000;
        serial::write(b"\x1b7\x1b[999;999H\x1b[6n\x1b8");
    }
}

pub fn serial_input(b: u8) {
    let mut q = QUESTION.lock();
    if time::now() > q.until && q.len == 0 {
        return input(&[b]);
    }
    let at = q.len;
    q.answer[at] = b;
    q.len += 1;
    let fits = match at {
        0 => b == 0x1B,
        1 => b == b'[',
        _ => b.is_ascii_digit() || b == b';' || b == b'R',
    };
    if fits && b == b'R' {
        let text = core::str::from_utf8(&q.answer[2..at]).unwrap_or("");
        if let Some((rows, cols)) = text.split_once(';') {
            if let (Ok(rows), Ok(cols)) = (rows.parse(), cols.parse()) {
                if q.size != Some((cols, rows)) {
                    q.size = Some((cols, rows));
                    RESIZED.store(true, Relaxed);
                }
            }
        }
        (q.len, q.until) = (0, 0);
    } else if !fits || q.len == q.answer.len() {
        // just someone typing
        let len = core::mem::take(&mut q.len);
        input(&q.answer[..len]);
    }
}

static RESIZED: AtomicBool = AtomicBool::new(false);

/// letters per line and lines, so that it fits on both ends
pub fn size() -> (usize, usize) {
    let serial = QUESTION.lock().size;
    match (screen::room(), serial) {
        (Some(a), Some(b)) => (a.0.min(b.0).max(10), a.1.min(b.1).max(3)),
        (a, b) => a.or(b).unwrap_or((80, 24)),
    }
}

// ---- for the kernel's idle moments ----

pub fn refresh() {
    if RESIZED.swap(false, Relaxed) {
        let (cols, rows) = size();
        screen::resize(cols, rows);
        if RAW.load(Relaxed) {
            // tell the program the way xterm reports its size
            input(format!("\x1b[8;{rows};{cols}t").as_bytes());
        }
    }
    screen::refresh();
}

pub fn init() {
    ask_size();
}

// ---- input, for programs ----

/// the programs that get the keys and ctrl-c
static FOREGROUND: AtomicU32 = AtomicU32::new(0);

pub fn set_foreground(group: u32) {
    FOREGROUND.store(group, Relaxed);
}

pub fn in_front() -> bool {
    process::current().is_none_or(|p| p.group == FOREGROUND.load(Relaxed))
}

pub fn foreground() -> u32 {
    FOREGROUND.load(Relaxed)
}

pub fn set_raw(raw: bool) {
    if RAW.swap(raw, Relaxed) != raw {
        let mut line = LINE.lock();
        line.typed.clear();
        line.done.clear();
    }
    if raw && QUESTION.lock().size.is_some() {
        ask_size(); // it may have changed since last time
    }
}

pub fn has_input() -> bool {
    let ring = RING.lock();
    ring.read < ring.written
}

/// is there something to read right now?
pub fn readable() -> bool {
    has_input() || !LINE.lock().done.is_empty()
}

fn next_byte() -> Option<u8> {
    let mut ring = RING.lock();
    if ring.read == ring.written {
        return None;
    }
    let b = ring.bytes[ring.read % INPUT];
    ring.read += 1;
    Some(b)
}

struct Line {
    typed: Vec<u8>,
    /// finished with enter, but not all of it was read yet
    done: Vec<u8>,
    /// inside of an arrow key or something like it: 1 after ESC, 2 after ESC [
    escape: u8,
}

static LINE: Lock<Line> = Lock::new(Line { typed: Vec::new(), done: Vec::new(), escape: 0 });

impl Line {
    /// returns true when the line is finished
    fn key(&mut self, b: u8) -> bool {
        match (self.escape, b) {
            (1, b'[' | b'O') => self.escape = 2,
            (1, _) => self.escape = 0,
            (2, 0x40..=0x7E) => self.escape = 0,
            (2, _) => {}
            (_, 0x1B) => self.escape = 1,
            (_, b'\r' | b'\n') => {
                write(b"\n");
                self.typed.push(b'\n');
                return true;
            }
            (_, 0x08 | 0x7F) => self.erase(),
            (_, 0x15) => {
                while !self.typed.is_empty() {
                    self.erase();
                }
            }
            (_, 0x04) => return true, // end of input, or a line without enter
            (_, b'\t' | 0x20..) => {
                self.typed.push(b);
                write(&[b]);
            }
            _ => {}
        }
        false
    }

    /// the last letter, on the screen too. it can be up to 4 bytes long
    fn erase(&mut self) {
        while let Some(b) = self.typed.pop() {
            if b & 0xC0 != 0x80 {
                write(b"\x08 \x08");
                break;
            }
        }
    }
}

/// blocks until there is something. 0 means end of input
pub fn read(buf: &mut [u8]) -> Result<usize, Error> {
    if !in_front() {
        return Ok(0); // the keys are for someone else
    }
    if RAW.load(Relaxed) {
        wait(has_input)?;
        let mut len = 0;
        while len < buf.len() {
            let Some(b) = next_byte() else { break };
            buf[len] = b;
            len += 1;
        }
        return Ok(len);
    }
    if LINE.lock().done.is_empty() {
        loop {
            if let Err(e) = wait(has_input) {
                LINE.lock().typed.clear();
                return Err(e);
            }
            let Some(b) = next_byte() else { continue };
            let mut line = LINE.lock();
            if line.key(b) {
                line.done = core::mem::take(&mut line.typed);
                break;
            }
        }
    }
    let mut line = LINE.lock();
    let len = line.done.len().min(buf.len());
    buf[..len].copy_from_slice(&line.done[..len]);
    line.done.drain(..len);
    Ok(len)
}
