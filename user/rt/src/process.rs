//! Starting other programs, and ending this one

use crate::{io, sys};
use abi::{call, terminal, Error, Spawn, SAME_GROUP};
use alloc::string::String;
use alloc::vec::Vec;
use alloc::{format, vec};
use core::sync::atomic::{AtomicU32, Ordering::Relaxed};

pub fn exit(status: i32) -> ! {
    io::flush();
    sys::exit(status)
}

pub fn id() -> u32 {
    sys::call(call::PID, [0; 4]).unwrap_or(0) as u32
}

/// who gets ctrl-c together with the new program
#[derive(Clone, Copy)]
pub enum Group {
    /// this program too
    Same,
    New,
    Join(u32),
}

/// `args` start with the name. `files` become its 0, 1 and 2
pub fn spawn(path: &str, args: &[&str], files: [u32; 3], group: Group, front: bool) -> Result<u32, Error> {
    io::flush();
    let mut list = Vec::new();
    for arg in args {
        list.extend_from_slice(arg.as_bytes());
        list.push(0);
    }
    sys::spawn(&Spawn {
        path: path.as_ptr(),
        path_len: path.len(),
        args: list.as_ptr(),
        args_len: list.len(),
        files,
        group: match group {
            Group::Same => SAME_GROUP,
            Group::New => 0,
            Group::Join(group) => group,
        },
        foreground: front as u32,
    })
}

/// how it ended, see `status`
pub fn wait(pid: u32) -> Result<i32, Error> {
    loop {
        match sys::wait(pid, true) {
            Ok(Some((_, status))) => return Ok(status),
            Ok(None) => {}
            Err(e) => return Err(e),
        }
    }
}

/// start a program and wait for its end
pub fn run(path: &str, args: &[&str]) -> Result<i32, Error> {
    wait(spawn(path, args, [0, 1, 2], Group::Same, false)?)
}

pub fn kill(pid: u32) -> Result<(), Error> {
    sys::call(call::KILL, [pid as u64, 0, 0, 0]).map(|_| ())
}

/// give the keys to another group of programs
pub fn set_front(group: u32) {
    let _ = sys::terminal(terminal::FOREGROUND, group as u64);
}

/// the group that gets the keys now
pub fn front() -> u32 {
    sys::terminal(terminal::FOREGROUND, 0).unwrap_or(0) as u32
}

static INTERRUPTED: AtomicU32 = AtomicU32::new(0);

/// ctrl-c doesn't end the program anymore, it has to ask `interrupted` now and then
pub fn catch_interrupt() {
    let _ = sys::call(call::ON_INTERRUPT, [INTERRUPTED.as_ptr() as u64, 0, 0, 0]);
}

/// was ctrl-c pressed? waiting for something gives Error::Interrupted until this was asked
pub fn interrupted() -> bool {
    INTERRUPTED.load(Relaxed) != 0 && INTERRUPTED.swap(0, Relaxed) != 0
}

/// what to start for a command: a program in /bin, or any file. scripts are
/// started with the program that can run them. gives its path and the first arguments
pub fn find(command: &str) -> Option<(String, Vec<String>)> {
    let is_file = |path: &str| crate::fs::stat(path).is_ok_and(|s| s.kind == abi::kind::FILE);
    let in_bin = format!("/bin/{command}");
    let path = if !command.contains('/') && is_file(&in_bin) {
        in_bin
    } else if is_file(command) {
        command.into()
    } else {
        return None;
    };
    for (ending, program) in [(".crisp", "crisp"), (".sh", "sh")] {
        if path.ends_with(ending) {
            return Some((format!("/bin/{program}"), vec![program.into(), path]));
        }
    }
    Some((path, vec![command.into()]))
}
