//! What the kernel and programs agree on: numbers, flags, structs, errors.
//!
//! A syscall takes its number in rax and up to four values in rdi, rsi, rdx and
//! r10. The answer comes back in rax, negative numbers are an `Error`. Strings
//! are a pointer and a length, always.

#![no_std]

/// syscalls. in comments: arguments -> answer
pub mod call {
    /// status -> never comes back
    pub const EXIT: u64 = 0;
    /// fd, buffer, length -> bytes read, 0 at the end
    pub const READ: u64 = 1;
    /// fd, buffer, length -> bytes written
    pub const WRITE: u64 = 2;
    /// path, length, flags from `open` -> fd
    pub const OPEN: u64 = 3;
    /// fd
    pub const CLOSE: u64 = 4;
    /// fd, offset, `seek` -> new position
    pub const SEEK: u64 = 5;
    /// path, length, &mut Stat
    pub const STAT: u64 = 6;
    /// fd, &mut Stat
    pub const STAT_FD: u64 = 7;
    /// fd of a directory, buffer, length -> bytes filled with entries, 0 at the
    /// end. an entry is its kind, the length of its name (one byte each), and the name
    pub const LIST: u64 = 8;
    /// path, length
    pub const MAKE_DIR: u64 = 9;
    /// path, length. a file
    pub const REMOVE: u64 = 10;
    /// path, length. an empty directory
    pub const REMOVE_DIR: u64 = 11;
    /// from, length, to, length. replaces what is there
    pub const RENAME: u64 = 12;
    /// file, length, new name, length
    pub const LINK: u64 = 13;
    /// fd, new size
    pub const TRUNCATE: u64 = 14;
    /// everything written so far, by anyone, survives a power cut after this
    pub const SYNC: u64 = 15;
    /// path, length
    pub const CHANGE_DIR: u64 = 16;
    /// buffer, length -> length of the path
    pub const CURRENT_DIR: u64 = 17;
    /// &mut [u32; 2], the end to read and the end to write
    pub const PIPE: u64 = 18;
    /// &Spawn -> pid
    pub const SPAWN: u64 = 19;
    /// pid or 0 for any child, &mut status, 1 to not wait -> pid, or 0 if none ended yet
    pub const WAIT: u64 = 20;
    /// pid
    pub const KILL: u64 = 21;
    /// -> own pid
    pub const PID: u64 = 22;
    /// milliseconds
    pub const SLEEP: u64 = 23;
    /// `clock` -> value
    pub const CLOCK: u64 = 24;
    /// bytes -> address of fresh memory, all zero
    pub const MAP: u64 = 25;
    /// address, bytes
    pub const UNMAP: u64 = 26;
    /// `terminal`, value -> depends
    pub const TERMINAL: u64 = 27;
    /// fd, milliseconds -> 1 if read() has something to say, 0 if the time is up
    pub const POLL: u64 = 28;
    /// &mut u32 that becomes 1 on ctrl-c, instead of ending the program. 0 undoes it
    pub const ON_INTERRUPT: u64 = 29;
    /// -> 63 random bits
    pub const RANDOM: u64 = 30;
    /// 0 switches the machine off, 1 restarts it
    pub const POWER: u64 = 31;
}

pub mod open {
    pub const READ: u64 = 1;
    pub const WRITE: u64 = 2;
    /// make the file if it isn't there
    pub const CREATE: u64 = 4;
    /// throw away the old contents
    pub const TRUNCATE: u64 = 8;
    /// every write goes to the end
    pub const APPEND: u64 = 16;
    /// fail if it is there already
    pub const NEW: u64 = 32;
}

pub mod seek {
    pub const START: u64 = 0;
    pub const HERE: u64 = 1;
    pub const END: u64 = 2;
}

pub mod clock {
    /// nanoseconds since boot
    pub const UPTIME: u64 = 0;
    /// milliseconds since 1970
    pub const UNIX: u64 = 1;
    /// nanoseconds this program spent on the cpu
    pub const CPU: u64 = 2;
}

pub mod terminal {
    /// 1: every key as it is, no echo, ctrl-c is a key too. 0: whole lines
    pub const RAW: u64 = 0;
    /// -> columns << 16 | rows
    pub const SIZE: u64 = 1;
    /// the group of programs that gets keys and ctrl-c, 0 changes nothing -> who had them
    pub const FOREGROUND: u64 = 2;
}

/// kinds of files, in Stat and in directory entries
pub mod kind {
    pub const FILE: u8 = 1;
    pub const DIR: u8 = 2;
    pub const TERMINAL: u8 = 3;
    pub const PIPE: u8 = 4;
    pub const DEVICE: u8 = 5;
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stat {
    pub kind: u8,
    pub inode: u32,
    pub links: u32,
    pub size: u64,
    /// bytes it takes on the disk
    pub space: u64,
    /// milliseconds since 1970
    pub modified: u64,
    pub created: u64,
}

#[repr(C)]
pub struct Spawn {
    pub path: *const u8,
    pub path_len: usize,
    /// arguments, each one followed by a zero byte. the first is the program's name
    pub args: *const u8,
    pub args_len: usize,
    /// what the new program finds as 0, 1 and 2
    pub files: [u32; 3],
    /// ctrl-c goes to a whole group. 0 starts a new one, SAME_GROUP stays in this one
    pub group: u32,
    /// 1 if its group gets the keys from now on
    pub foreground: u32,
}

pub const SAME_GROUP: u32 = u32::MAX;

/// how a program ended: 0 to 255 is what it said itself, above that the kernel
/// had to end it
pub mod status {
    /// ctrl-c or the kill syscall
    pub const KILLED: i32 = 256;
    /// touched memory it doesn't own, or something else that is not allowed
    pub const FAULT: i32 = 257;
    pub const STACK_OVERFLOW: i32 = 258;
    pub const OUT_OF_MEMORY: i32 = 259;
    pub const INTERRUPTED: i32 = 260;

    pub fn describe(status: i32) -> Option<&'static str> {
        Some(match status {
            KILLED => "killed",
            FAULT => "crashed, see /proc/log",
            STACK_OVERFLOW => "stack overflow",
            OUT_OF_MEMORY => "out of memory",
            _ => return None,
        })
    }
}

macro_rules! errors {
    ($($number:literal $name:ident $text:literal,)*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        #[repr(u8)]
        pub enum Error { $($name = $number,)* }

        impl Error {
            pub fn from_number(n: u64) -> Error {
                match n { $($number => Error::$name,)* _ => Error::Unknown }
            }
        }

        impl core::fmt::Display for Error {
            fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
                f.write_str(match self { $(Error::$name => $text,)* })
            }
        }
    };
}

errors! {
    1 NotFound "no such file or directory",
    2 Exists "already exists",
    3 NotDir "not a directory",
    4 IsDir "is a directory",
    5 NotEmpty "directory is not empty",
    6 NoSpace "disk is full",
    7 BadName "bad file name",
    8 TooBig "too big",
    9 Io "disk error",
    10 Damaged "filesystem is damaged",
    11 BadFile "not an open file, or not open for this",
    12 NotAllowed "not allowed",
    13 NotAProgram "not a program",
    14 Interrupted "interrupted",
    15 BrokenPipe "nobody reads the other end",
    16 NoMemory "out of memory",
    17 Invalid "invalid argument",
    18 NoChild "no such process",
    19 TooManyFiles "too many open files",
    20 IntoItself "can't move a directory into itself",
    21 Unknown "unknown error",
}

/// what goes back in rax
pub fn encode(result: Result<u64, Error>) -> u64 {
    match result {
        Ok(n) => n,
        Err(e) => (e as u64).wrapping_neg(),
    }
}

pub fn decode(rax: u64) -> Result<u64, Error> {
    if (rax as i64) < 0 {
        Err(Error::from_number(rax.wrapping_neg()))
    } else {
        Ok(rax)
    }
}
