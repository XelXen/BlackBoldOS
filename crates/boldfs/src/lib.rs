//! BoldFS: a small filesystem with directories, hard links and a journal.
//!
//! No std and no knowledge of the kernel, so the same code runs inside
//! BlackBoldOS, in the host tool that builds disk images, and in tests that
//! pull the plug after every single write.

#![no_std]
extern crate alloc;

mod check;
mod dir;
mod fs;
mod layout;
mod store;

pub use check::Report;
pub use dir::MAX_NAME;
pub use fs::{format, normalize, Entry, Fs, Stat, Usage};
pub use layout::{Kind, Super, BLOCK, MAX_FILE, MIN_BLOCKS, ROOT};

/// a disk, seen as 4 KiB blocks. buffers are always whole blocks, maybe several
pub trait Device {
    fn blocks(&self) -> u32;
    fn read(&mut self, block: u32, buf: &mut [u8]) -> Result<(), Error>;
    fn write(&mut self, block: u32, buf: &[u8]) -> Result<(), Error>;
    /// returns once everything written so far survives a power cut
    fn flush(&mut self) -> Result<(), Error>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Io,
    NotBoldFs,
    Corrupt(&'static str),
    NotFound,
    Exists,
    NotDir,
    IsDir,
    NotEmpty,
    NoSpace,
    BadName,
    NameTooLong,
    TooBig,
    /// the root directory can't be moved or removed
    Root,
    /// a directory can't be moved into itself
    IntoItself,
}

impl core::fmt::Display for Error {
    fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        let text = match self {
            Error::Io => "disk error",
            Error::NotBoldFs => "not a BoldFS disk",
            Error::Corrupt(what) => return write!(f, "filesystem is damaged: {what}"),
            Error::NotFound => "no such file or directory",
            Error::Exists => "already exists",
            Error::NotDir => "not a directory",
            Error::IsDir => "is a directory",
            Error::NotEmpty => "directory is not empty",
            Error::NoSpace => "disk is full",
            Error::BadName => "bad file name",
            Error::NameTooLong => "file name is too long",
            Error::TooBig => "file is too big",
            Error::Root => "can't do that to the root directory",
            Error::IntoItself => "can't move a directory into itself",
        };
        f.write_str(text)
    }
}
