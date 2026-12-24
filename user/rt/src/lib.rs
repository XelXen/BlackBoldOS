//! What every BlackBoldOS program needs: a start, memory, files, printing, other
//! programs, keys. `keys`, `line` and `screen` don't talk to the kernel, so they can
//! be tested on the computer that builds all of this.

#![no_std]

extern crate alloc;

pub mod fs;
pub mod glob;
#[cfg(target_os = "none")]
mod heap;
#[macro_use]
pub mod io;
pub mod keys;
pub mod line;
pub mod math;
pub mod pattern;
pub mod process;
pub mod screen;
pub mod sys;
pub mod terminal;
pub mod time;

pub use abi::terminal as sys_terminal;
pub use abi::{call, kind, open, status, Error, Stat};
pub use alloc::borrow::ToOwned;
pub use alloc::string::{String, ToString};
pub use alloc::vec::Vec;
pub use alloc::{boxed::Box, format, vec};

use core::fmt::Display;
use core::sync::atomic::{AtomicBool, Ordering::Relaxed};

/// `rt::main!(main);` makes this function the start of the program
#[macro_export]
macro_rules! main {
    ($main:path) => {
        #[no_mangle]
        extern "C" fn _start(args: *const u8, len: usize) -> ! {
            unsafe { $crate::start(args, len, $main) }
        }
    };
}

static mut ARGS: &[u8] = &[];

/// # Safety
/// only for `main!`, with what the kernel gave to _start
pub unsafe fn start<T: Outcome>(args: *const u8, len: usize, main: fn() -> T) -> ! {
    if len > 0 {
        ARGS = core::slice::from_raw_parts(args, len);
    }
    process::exit(main().status())
}

/// what main may give back
pub trait Outcome {
    fn status(self) -> i32;
}

impl Outcome for () {
    fn status(self) -> i32 {
        COMPLAINED.load(Relaxed) as i32
    }
}

impl Outcome for i32 {
    fn status(self) -> i32 {
        self
    }
}

impl<T: Outcome, E: Display> Outcome for Result<T, E> {
    fn status(self) -> i32 {
        match self {
            Ok(outcome) => outcome.status(),
            Err(e) => {
                eprintln!("{}: {e}", name());
                1
            }
        }
    }
}

static COMPLAINED: AtomicBool = AtomicBool::new(false);

/// print what went wrong, but go on. the program ends with 1 then
pub fn complain(what: impl Display) {
    eprintln!("{}: {what}", name());
    COMPLAINED.store(true, Relaxed);
}

/// the first one is the name of the program
pub fn args() -> Vec<&'static str> {
    let all = unsafe { ARGS };
    let all = all.strip_suffix(&[0]).unwrap_or(all);
    all.split(|b| *b == 0).map(|a| core::str::from_utf8(a).unwrap_or("?")).collect()
}

/// what the program was started as, without the directory
pub fn name() -> &'static str {
    let name = args().first().copied().unwrap_or("?");
    name.rsplit('/').next().unwrap_or(name)
}

/// options like -a or -n 5, and everything that isn't one
pub struct Options {
    given: Vec<(char, &'static str)>,
    pub rest: Vec<&'static str>,
}

/// `known` has the letters that are allowed, with a ':' behind the ones that take
/// a value. '#' stands for a number like in -20
pub fn options(known: &str) -> Result<Options, String> {
    let mut found = Options { given: Vec::new(), rest: Vec::new() };
    let mut args = args().into_iter().skip(1);
    while let Some(arg) = args.next() {
        let Some(letters) = arg.strip_prefix('-').filter(|l| !l.is_empty()) else {
            found.rest.push(arg);
            continue;
        };
        if arg == "--" {
            found.rest.extend(args);
            break;
        }
        if known.contains('#') && letters.bytes().all(|b| b.is_ascii_digit()) {
            found.given.push(('#', letters));
            continue;
        }
        for (at, c) in letters.char_indices() {
            let place = known.find(c).filter(|_| c != ':' && c != '#');
            let place = place.ok_or_else(|| format!("no option -{c}, try: help {}", name()))?;
            if known[place + c.len_utf8()..].starts_with(':') {
                let glued = &letters[at + c.len_utf8()..];
                let value = if glued.is_empty() { args.next() } else { Some(glued) };
                found.given.push((c, value.ok_or_else(|| format!("-{c} needs a value"))?));
                break;
            }
            found.given.push((c, ""));
        }
    }
    Ok(found)
}

impl Options {
    /// the files to read. none means what comes through the pipe, that is "-"
    pub fn inputs(&self) -> Vec<&'static str> {
        if self.rest.is_empty() {
            vec!["-"]
        } else {
            self.rest.clone()
        }
    }

    pub fn has(&self, letter: char) -> bool {
        self.value(letter).is_some()
    }

    /// the last one wins
    pub fn value(&self, letter: char) -> Option<&'static str> {
        self.given.iter().rev().find(|(c, _)| *c == letter).map(|(_, value)| *value)
    }

    pub fn number(&self, letter: char) -> Result<Option<u64>, String> {
        self.value(letter).map(|v| v.parse().map_err(|_| format!("'{v}' is not a number"))).transpose()
    }
}

/// 63 bits, the highest one is always 0
pub fn random() -> u64 {
    sys::call(abi::call::RANDOM, [0; 4]).unwrap_or(0)
}

/// says which file an error is about
pub trait About<T> {
    fn about(self, what: &str) -> Result<T, String>;
}

impl<T> About<T> for Result<T, Error> {
    fn about(self, what: &str) -> Result<T, String> {
        self.map_err(|e| format!("{what}: {e}"))
    }
}

#[cfg(target_os = "none")]
#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    // the reason may be that memory ran out, so don't use any
    struct Out;
    impl core::fmt::Write for Out {
        fn write_str(&mut self, s: &str) -> core::fmt::Result {
            let _ = sys::write(2, s.as_bytes());
            Ok(())
        }
    }
    let _ = core::fmt::write(&mut Out, format_args!("{info}\n"));
    sys::exit(101)
}
