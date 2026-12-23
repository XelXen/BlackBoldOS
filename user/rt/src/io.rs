//! print! and reading line by line

use crate::fs::File;
use crate::{process, sys};
use abi::Error;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::fmt::{Arguments, Write};

struct Out {
    waiting: Vec<u8>,
    /// a person is watching, so show every line as soon as it is complete
    terminal: Option<bool>,
}

static mut OUT: Out = Out { waiting: Vec::new(), terminal: None };

#[macro_export]
macro_rules! print {
    ($($x:tt)*) => { $crate::io::print(core::format_args!($($x)*)) };
}

#[macro_export]
macro_rules! println {
    () => { $crate::print!("\n") };
    ($($x:tt)*) => { $crate::io::print(core::format_args!("{}\n", core::format_args!($($x)*))) };
}

/// for errors, they still show up when the output goes into a file
#[macro_export]
macro_rules! eprintln {
    ($($x:tt)*) => { $crate::io::print_error(core::format_args!("{}\n", core::format_args!($($x)*))) };
}

impl Write for Out {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        self.write(s.as_bytes());
        Ok(())
    }
}

fn out() -> &'static mut Out {
    let out = &raw mut OUT;
    unsafe { &mut *out }
}

impl Out {
    fn write(&mut self, data: &[u8]) {
        self.waiting.extend_from_slice(data);
        let full = self.waiting.len() >= 16 * 1024;
        if full || data.contains(&b'\n') && *self.terminal.get_or_insert_with(|| File { fd: 1 }.is_terminal())
        {
            self.flush();
        }
    }

    fn flush(&mut self) {
        let data = core::mem::take(&mut self.waiting);
        if data.is_empty() {
            return;
        }
        match (File { fd: 1 }).write_all(&data) {
            Ok(()) => {}
            // the reader has seen enough, like in "cat book | head"
            Err(Error::BrokenPipe) => sys::exit(1),
            // main will find out about it soon enough
            Err(Error::Interrupted) => {}
            Err(e) => {
                eprintln!("{}: can't write: {e}", crate::name());
                sys::exit(1)
            }
        }
        self.waiting = data;
        self.waiting.clear();
    }
}

pub fn print(what: Arguments) {
    let _ = out().write_fmt(what);
}

pub fn write(data: &[u8]) {
    out().write(data);
}

pub fn print_error(what: Arguments) {
    flush();
    let mut text = String::new();
    let _ = text.write_fmt(what);
    let _ = File { fd: 2 }.write_all(text.as_bytes());
}

pub fn flush() {
    out().flush();
}

/// reads a file line by line
pub struct Lines {
    file: File,
    buf: Vec<u8>,
    at: usize,
    len: usize,
}

impl Lines {
    pub fn new(file: File) -> Lines {
        Lines { file, buf: vec![0; 32 * 1024], at: 0, len: 0 }
    }

    pub fn stdin() -> Lines {
        Lines::new(File { fd: 0 })
    }

    /// with the line break, if there is one. None at the end
    pub fn next_bytes(&mut self) -> Result<Option<Vec<u8>>, Error> {
        let mut line = Vec::new();
        loop {
            if self.at == self.len {
                if self.file.fd == 0 {
                    flush(); // there may be a question waiting
                }
                self.at = 0;
                self.len = self.file.read(&mut self.buf)?;
                if self.len == 0 {
                    return Ok(if line.is_empty() { None } else { Some(line) });
                }
            }
            let rest = &self.buf[self.at..self.len];
            if let Some(end) = rest.iter().position(|b| *b == b'\n') {
                line.extend_from_slice(&rest[..=end]);
                self.at += end + 1;
                return Ok(Some(line));
            }
            line.extend_from_slice(rest);
            self.at = self.len;
        }
    }

    /// without the line break
    pub fn next_line(&mut self) -> Result<Option<String>, Error> {
        Ok(self.next_bytes()?.map(|mut line| {
            if line.last() == Some(&b'\n') {
                line.pop();
            }
            crate::fs::text(line)
        }))
    }
}

/// stops with an error message if the program was interrupted or the disk is broken
pub fn check<T>(result: Result<T, Error>) -> T {
    match result {
        Ok(value) => value,
        Err(e) => {
            eprintln!("{}: {e}", crate::name());
            process::exit(1)
        }
    }
}
