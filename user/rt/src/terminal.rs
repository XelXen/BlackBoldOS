//! The terminal, for programs that want more than printing lines

use crate::keys::{self, Code, Key};
use crate::line::{Completion, End, Line};
use crate::{io, sys};
use abi::{terminal, Error};
use alloc::string::String;
use alloc::vec::Vec;

/// every key arrives as it is typed, until this is dropped
pub struct Raw(());

impl Raw {
    pub fn new() -> Raw {
        let _ = sys::terminal(terminal::RAW, 1);
        Raw(())
    }
}

impl Default for Raw {
    fn default() -> Self {
        Raw::new()
    }
}

impl Drop for Raw {
    fn drop(&mut self) {
        let _ = sys::terminal(terminal::RAW, 0);
    }
}

/// columns and rows
pub fn size() -> (usize, usize) {
    match sys::terminal(terminal::SIZE, 0) {
        Ok(size) => (((size >> 16) as usize).max(1), ((size & 0xFFFF) as usize).max(1)),
        Err(_) => (80, 24),
    }
}

/// keys from the terminal, in raw mode
pub struct Keys {
    fd: u32,
    bytes: Vec<u8>,
    /// how many bytes to take at once
    step: usize,
    /// one that nobody has asked for yet
    next: Option<Key>,
}

impl Keys {
    pub fn new(fd: u32) -> Keys {
        Keys { fd, bytes: Vec::new(), step: 1024, next: None }
    }

    /// never takes more than the next key. what was typed ahead after a command is
    /// meant for the program that it starts
    pub fn one_by_one(fd: u32) -> Keys {
        Keys { step: 1, ..Keys::new(fd) }
    }

    /// is there another one already? if not, this is a good time to show something
    pub fn waiting(&mut self) -> bool {
        while self.next.is_none() {
            self.next = self.parse();
            // more bytes don't have to be a key that anybody knows
            if self.next.is_none() {
                match sys::poll(self.fd, 0) {
                    Ok(true) if self.read().is_ok() => continue,
                    Ok(false) => break,
                    _ => return true, // next_key says what is wrong
                }
            }
        }
        self.next.is_some() || !self.bytes.is_empty()
    }

    /// the first of those that have arrived
    fn parse(&mut self) -> Option<Key> {
        while let Some((key, len)) = keys::parse(&self.bytes) {
            self.bytes.drain(..len);
            if key.code != Code::Unknown {
                return Some(key);
            }
        }
        None
    }

    fn read(&mut self) -> Result<(), Error> {
        let mut buf = [0; 1024];
        match sys::read(self.fd, &mut buf[..self.step])? {
            0 => Err(Error::Io), // the terminal belongs to someone else now
            n => {
                self.bytes.extend_from_slice(&buf[..n]);
                Ok(())
            }
        }
    }

    /// waits for the next key
    pub fn next_key(&mut self) -> Result<Key, Error> {
        loop {
            if let Some(mut key) = self.next.take().or_else(|| self.parse()) {
                if let Code::Size(..) = key.code {
                    // it has to fit on the computer's own screen too
                    let (columns, rows) = size();
                    key.code = Code::Size(columns as u16, rows as u16);
                }
                return Ok(key);
            }
            // the start of something longer comes in one go. so if nothing follows, then
            // it was only the escape key, or alt with [ or O
            if matches!(self.bytes[..], [0x1B] | [0x1B, _]) && !sys::poll(self.fd, 40)? {
                self.bytes.remove(0);
                return Ok(Key::new(Code::Escape));
            }
            self.read()?;
        }
    }
}

/// asks for one line. with arrow keys, history and completion
pub fn read_line(
    keys: &mut Keys,
    prompt: &str,
    history: &[String],
    mut complete: impl FnMut(&str) -> Completion,
) -> Result<End, Error> {
    let _raw = Raw::new();
    let mut out = String::new();
    let mut line = Line::new(prompt, size().0, history, &mut out);
    loop {
        // what was typed ahead comes in one go, and is shown in one go
        if !keys.waiting() || out.len() > 4096 {
            io::write(out.as_bytes());
            io::flush();
            out.clear();
        }
        let key = keys.next_key()?;
        if let Some(end) = line.key(key, &mut complete, &mut out) {
            io::write(out.as_bytes());
            io::flush();
            return Ok(end);
        }
    }
}
