//! The bare syscalls, see `abi` for what they do

use abi::{call, Error, Spawn, Stat};

#[cfg(target_os = "none")]
#[inline(always)]
pub fn call(number: u64, args: [u64; 4]) -> Result<u64, Error> {
    let answer;
    unsafe {
        core::arch::asm!(
            "syscall",
            inlateout("rax") number => answer,
            in("rdi") args[0],
            in("rsi") args[1],
            in("rdx") args[2],
            in("r10") args[3],
            out("rcx") _,
            out("r11") _,
            options(nostack)
        )
    };
    abi::decode(answer)
}

/// there is no BlackBoldOS underneath when the tests run
#[cfg(not(target_os = "none"))]
pub fn call(_: u64, _: [u64; 4]) -> Result<u64, Error> {
    Err(Error::NotAllowed)
}

fn done(_: u64) {}

fn of(s: &str) -> (u64, u64) {
    (s.as_ptr() as u64, s.len() as u64)
}

pub fn exit(status: i32) -> ! {
    let _ = call(call::EXIT, [status as u64, 0, 0, 0]);
    unreachable!()
}

pub fn read(fd: u32, buf: &mut [u8]) -> Result<usize, Error> {
    call(call::READ, [fd as u64, buf.as_mut_ptr() as u64, buf.len() as u64, 0]).map(|n| n as usize)
}

pub fn write(fd: u32, data: &[u8]) -> Result<usize, Error> {
    call(call::WRITE, [fd as u64, data.as_ptr() as u64, data.len() as u64, 0]).map(|n| n as usize)
}

pub fn open(path: &str, flags: u64) -> Result<u32, Error> {
    let (at, len) = of(path);
    call(call::OPEN, [at, len, flags, 0]).map(|fd| fd as u32)
}

pub fn close(fd: u32) -> Result<(), Error> {
    call(call::CLOSE, [fd as u64, 0, 0, 0]).map(done)
}

pub fn seek(fd: u32, offset: i64, from: u64) -> Result<u64, Error> {
    call(call::SEEK, [fd as u64, offset as u64, from, 0])
}

pub fn stat(path: &str) -> Result<Stat, Error> {
    let mut stat = Stat::default();
    let (at, len) = of(path);
    call(call::STAT, [at, len, &raw mut stat as u64, 0]).map(|_| stat)
}

pub fn stat_fd(fd: u32) -> Result<Stat, Error> {
    let mut stat = Stat::default();
    call(call::STAT_FD, [fd as u64, &raw mut stat as u64, 0, 0]).map(|_| stat)
}

pub fn list(fd: u32, buf: &mut [u8]) -> Result<usize, Error> {
    call(call::LIST, [fd as u64, buf.as_mut_ptr() as u64, buf.len() as u64, 0]).map(|n| n as usize)
}

/// the calls that only take one path
pub fn with_path(number: u64, path: &str) -> Result<(), Error> {
    let (at, len) = of(path);
    call(number, [at, len, 0, 0]).map(done)
}

/// rename and link
pub fn with_paths(number: u64, a: &str, b: &str) -> Result<(), Error> {
    call(number, [of(a).0, of(a).1, of(b).0, of(b).1]).map(done)
}

pub fn truncate(fd: u32, size: u64) -> Result<(), Error> {
    call(call::TRUNCATE, [fd as u64, size, 0, 0]).map(done)
}

pub fn sync() -> Result<(), Error> {
    call(call::SYNC, [0; 4]).map(done)
}

pub fn current_dir(buf: &mut [u8]) -> Result<usize, Error> {
    call(call::CURRENT_DIR, [buf.as_mut_ptr() as u64, buf.len() as u64, 0, 0]).map(|n| n as usize)
}

pub fn pipe() -> Result<[u32; 2], Error> {
    let mut ends = [0u32; 2];
    call(call::PIPE, [ends.as_mut_ptr() as u64, 0, 0, 0]).map(|_| ends)
}

pub fn spawn(what: &Spawn) -> Result<u32, Error> {
    call(call::SPAWN, [what as *const Spawn as u64, 0, 0, 0]).map(|pid| pid as u32)
}

/// pid 0 is any child. gives None if it hasn't ended and `block` is false
pub fn wait(pid: u32, block: bool) -> Result<Option<(u32, i32)>, Error> {
    let mut status = 0i32;
    let pid = call(call::WAIT, [pid as u64, &raw mut status as u64, !block as u64, 0])?;
    Ok(if pid == 0 { None } else { Some((pid as u32, status)) })
}

pub fn map(len: usize) -> Result<*mut u8, Error> {
    call(call::MAP, [len as u64, 0, 0, 0]).map(|addr| addr as *mut u8)
}

/// # Safety
/// nobody may use this memory anymore
pub unsafe fn unmap(at: *mut u8, len: usize) -> Result<(), Error> {
    call(call::UNMAP, [at as u64, len as u64, 0, 0]).map(done)
}

pub fn terminal(what: u64, value: u64) -> Result<u64, Error> {
    call(call::TERMINAL, [what, value, 0, 0])
}

pub fn poll(fd: u32, ms: u64) -> Result<bool, Error> {
    call(call::POLL, [fd as u64, ms, 0, 0]).map(|n| n == 1)
}

pub fn clock(which: u64) -> u64 {
    call(call::CLOCK, [which, 0, 0, 0]).unwrap_or(0)
}
