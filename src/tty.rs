// the console: keyboard and serial line in, screen and serial line out. both
// ends show the same thing

use crate::lock::{IrqLock, Lock};
use crate::process::{self, wait};
use crate::{screen, serial, time};
use abi::Error;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};

const INPUT: usize = 4096;
/// after this time without anybody reading we don't believe any more that it happens soon
const PATIENCE: u64 = 1_000_000_000;

struct Ring {
    bytes: [u8; INPUT],
    read: usize,
    written: usize,
    last_read: u64,
}

impl Ring {
    /// is it better to wait before more comes in? whatever doesn't fit is lost. but
    /// ctrl-c has to get through, even if a program never reads anything
    fn full(&self) -> bool {
        self.written - self.read > INPUT - 32 && time::now() < self.last_read + PATIENCE
    }
}

/// keys that nobody has read yet
static RING: IrqLock<Ring> = IrqLock::new(Ring { bytes: [0; INPUT], read: 0, written: 0, last_read: 0 });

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

/// the terminal at the other end of the serial line has a size too. it comes in two ways:
/// "ESC [ rows ; cols R" if we asked, that is only for us. and "ESC [ 8 ; rows ; cols t"
/// whenever there is a new one. that is a key like any other, we only have a look at it
struct Report {
    /// what may be one, as far as it came
    bytes: [u8; 16],
    len: usize,
    /// so many of these bytes are with the programs already
    passed: usize,
    /// don't hold back the others any longer than this. 0 if we didn't ask
    until: u64,
    size: Option<(usize, usize)>,
}

static REPORT: IrqLock<Report> =
    IrqLock::new(Report { bytes: [0; 16], len: 0, passed: 0, until: 0, size: None });

/// send the cursor far away, then ask where it ended up
fn ask_size() {
    if serial::present() {
        REPORT.lock().until = time::now() + 1_000_000_000;
        serial::write(b"\x1b7\x1b[999;999H\x1b[6n\x1b8");
    }
}

impl Report {
    /// the next byte from the serial line
    fn feed(&mut self, b: u8) {
        if b == 0x1B {
            self.pass_on(); // something new starts here
            (self.len, self.passed) = (0, 0);
        } else if self.len == 0 {
            return input(&[b]);
        }
        self.bytes[self.len] = b;
        self.len += 1;
        let more = match self.len {
            1 => true,
            2 => b == b'[',
            len => (b.is_ascii_digit() || b == b';') && len < self.bytes.len(),
        };
        if more {
            if self.until == 0 {
                self.pass_on(); // it can't be the answer
            }
            return;
        }
        self.look();
        self.pass_on();
        (self.len, self.passed) = (0, 0);
    }

    fn pass_on(&mut self) {
        input(&self.bytes[self.passed..self.len]);
        self.passed = self.len;
    }

    /// it is complete. so was it one?
    fn look(&mut self) {
        let text = core::str::from_utf8(&self.bytes[2..self.len]).unwrap_or("");
        let report = text.strip_prefix("8;").and_then(|rest| rest.strip_suffix('t'));
        // without a question this is F3
        let answer = text.strip_suffix('R').filter(|_| self.until > 0 && self.passed == 0);
        let Some(numbers) = report.or(answer) else { return };
        let Some((rows, cols)) = numbers.split_once(';') else { return };
        let (Ok(rows), Ok(cols)) = (rows.parse::<u16>(), cols.parse::<u16>()) else { return };
        let size = Some((cols.into(), rows.into()));
        // some say 0 when they don't know
        let new = rows > 0 && cols > 0 && self.size != size;
        if new {
            self.size = size;
            RESIZED.store(true, Relaxed);
        }
        if answer.is_some() {
            if new && RAW.load(Relaxed) {
                // the program should know. so it gets the other one instead
                input(b"\x1b[8;");
                input(numbers.as_bytes());
                input(b"t");
            }
            (self.until, self.passed) = (0, self.len);
        }
    }

    /// no answer came, or not all of it. so it was only keys
    fn stop_waiting(&mut self) {
        if self.until > 0 && time::now() > self.until {
            self.until = 0;
            self.pass_on();
        }
    }
}

/// the serial line has to wait, somebody pastes faster than the program reads
static HELD: AtomicBool = AtomicBool::new(false);

/// from the interrupt: something came in over the serial line
pub fn serial_ready() {
    let mut buf = [0; serial::MANY];
    while !RING.lock().full() {
        let bytes = serial::read(&mut buf);
        if bytes.is_empty() {
            return;
        }
        bytes.iter().for_each(|b| REPORT.lock().feed(*b));
    }
    HELD.store(true, Relaxed);
    serial::listen(false);
}

fn listen_again() {
    if HELD.load(Relaxed) && !RING.lock().full() {
        HELD.store(false, Relaxed);
        serial::listen(true); // the interrupt comes at once if there is something
    }
}

/// letters per line and lines, so that it fits on both ends. whoever knows them can count
/// on the screen having that size too
pub fn size() -> (usize, usize) {
    let serial = REPORT.lock().size;
    let (cols, rows) = match (screen::room(), serial) {
        (Some(a), Some(b)) => (a.0.min(b.0), a.1.min(b.1)),
        (a, b) => a.or(b).unwrap_or((80, 24)),
    };
    // programs don't have to cope with less
    let (cols, rows) = (cols.max(10), rows.max(3));
    screen::resize(cols, rows);
    (cols, rows)
}

/// the other end has a new size, and the screen maybe not yet
static RESIZED: AtomicBool = AtomicBool::new(false);

// ---- for the kernel's idle moments ----

pub fn refresh() {
    REPORT.lock().stop_waiting();
    listen_again();
    if RESIZED.swap(false, Relaxed) {
        size();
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
    if raw && REPORT.lock().size.is_some() {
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
    ring.last_read = time::now();
    Some(b)
}

struct Line {
    typed: Vec<u8>,
    /// finished with enter, but not all of it was read yet
    done: Vec<u8>,
    /// what the user should see of it. every write takes time, so not letter by letter
    echo: Vec<u8>,
    /// inside of an arrow key or something like it: 1 after ESC, 2 after ESC [
    escape: u8,
}

static LINE: Lock<Line> =
    Lock::new(Line { typed: Vec::new(), done: Vec::new(), echo: Vec::new(), escape: 0 });

impl Line {
    /// returns true when the line is finished
    fn key(&mut self, b: u8) -> bool {
        match (self.escape, b) {
            (_, 0x1B) => self.escape = 1, // even if the one before isn't complete
            (1, b'[' | b'O') => self.escape = 2,
            (1, _) => self.escape = 0,
            (2, 0x40..=0x7E) => self.escape = 0,
            (2, _) => {}
            (_, b'\r' | b'\n') => {
                self.echo.push(b'\n');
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
                self.echo.push(b);
            }
            _ => {}
        }
        false
    }

    /// the last letter, on the screen too. it can be up to 4 bytes long
    fn erase(&mut self) {
        while let Some(b) = self.typed.pop() {
            if b & 0xC0 != 0x80 {
                self.echo.extend(b"\x08 \x08");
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
        listen_again();
        return Ok(len);
    }
    if LINE.lock().done.is_empty() {
        loop {
            if let Err(e) = wait(has_input) {
                LINE.lock().typed.clear();
                return Err(e);
            }
            let mut line = LINE.lock();
            let mut finished = false;
            while !finished {
                let Some(b) = next_byte() else { break };
                finished = line.key(b);
            }
            write(&core::mem::take(&mut line.echo));
            if finished {
                line.done = core::mem::take(&mut line.typed);
                break;
            }
        }
    }
    listen_again();
    let mut line = LINE.lock();
    let len = line.done.len().min(buf.len());
    buf[..len].copy_from_slice(&line.done[..len]);
    line.done.drain(..len);
    Ok(len)
}
