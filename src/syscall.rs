// what programs can ask for, see crates/abi for the details

use crate::files::{self, File};
use crate::idt::{self, Frame};
use crate::process::{self, me};
use crate::{acpi, cpu, disk, gdt, time, tty};
use abi::{call, clock, terminal, Error, Spawn, Stat, SAME_GROUP};
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

/// at most this much per read or write, programs come back for the rest
const MOST: u64 = 256 * 1024;
const LONGEST_PATH: u64 = 4096;
const LONGEST_ARGS: usize = 256 * 1024;

pub fn init() {
    const EFER: u32 = 0xC000_0080;
    const STAR: u32 = 0xC000_0081;
    const LSTAR: u32 = 0xC000_0082;
    const FMASK: u32 = 0xC000_0084;
    unsafe {
        cpu::wrmsr(STAR, (gdt::KERNEL_CODE as u64) << 32 | (gdt::KERNEL_DATA as u64) << 48);
        cpu::wrmsr(LSTAR, idt::syscall_entry as *const () as u64);
        cpu::wrmsr(FMASK, 0x4_4700); // no interrupts until we are on our own stack
        cpu::wrmsr(EFER, cpu::rdmsr(EFER) | 1);
    }
}

pub fn handle(frame: &mut Frame) {
    let args = [frame.rdi, frame.rsi, frame.rdx, frame.r10];
    frame.rax = abi::encode(run(frame.rax, args));
}

fn run(number: u64, [a, b, c, d]: [u64; 4]) -> Result<u64, Error> {
    let done = |_: ()| 0;
    match number {
        call::EXIT => process::exit(a as i32 & 0xFF),
        call::READ => read(a, b, c, |file, buf| file.read(buf)),
        call::LIST => read(a, b, c, |file, buf| file.list(buf)),
        call::WRITE => {
            let file = file(a)?;
            let mut data = vec![0; c.min(MOST) as usize];
            me().space.read(b, &mut data)?;
            file.write(&data).map(|n| n as u64)
        }
        call::OPEN => process::new_file(File::open(&path(a, b)?, c)?),
        call::CLOSE => {
            let slot = me().files.get_mut(a as usize).ok_or(Error::BadFile)?;
            slot.take().ok_or(Error::BadFile).map(|_| 0)
        }
        call::SEEK => file(a)?.seek(b as i64, c),
        call::STAT => write_stat(c, files::stat(&path(a, b)?)?),
        call::STAT_FD => write_stat(b, file(a)?.stat()?),
        call::MAKE_DIR => files::make_dir(&path(a, b)?).map(done),
        call::REMOVE => files::remove(&path(a, b)?).map(done),
        call::REMOVE_DIR => files::remove_dir(&path(a, b)?).map(done),
        call::RENAME => files::rename(&path(a, b)?, &path(c, d)?).map(done),
        call::LINK => files::link(&path(a, b)?, &path(c, d)?).map(done),
        call::TRUNCATE => file(a)?.truncate(b).map(done),
        call::SYNC => files::sync().map(done),
        call::CHANGE_DIR => {
            let path = path(a, b)?;
            if files::stat(&path)?.kind != abi::kind::DIR {
                return Err(Error::NotDir);
            }
            me().dir = path;
            Ok(0)
        }
        call::CURRENT_DIR => {
            let dir = me().dir.clone();
            if dir.len() as u64 > b {
                return Err(Error::TooBig);
            }
            me().space.write(a, dir.as_bytes())?;
            Ok(dir.len() as u64)
        }
        call::PIPE => {
            let (from, to) = File::pipe();
            let ends = [process::new_file(from)? as u32, process::new_file(to)? as u32];
            write_struct(a, &ends)
        }
        call::SPAWN => spawn(a),
        call::WAIT => {
            let (pid, status) = process::wait_for_child(a as u32, c == 0)?;
            if pid != 0 && b != 0 {
                write_struct(b, &status)?;
            }
            Ok(pid as u64)
        }
        call::KILL => process::kill(a as u32).map(done),
        call::PID => Ok(me().pid as u64),
        call::SLEEP => {
            let end = time::now().saturating_add(a.saturating_mul(1_000_000));
            process::wait(|| time::now() >= end).map(done)
        }
        call::CLOCK => match a {
            clock::UPTIME => Ok(time::now()),
            clock::UNIX => Ok(time::unix_ms()),
            clock::CPU => Ok(me().cpu_time),
            _ => Err(Error::Invalid),
        },
        call::MAP => me().space.map(a),
        call::UNMAP => me().space.unmap(a, b).map(done),
        call::TERMINAL => match a {
            terminal::RAW => {
                if tty::in_front() {
                    tty::set_raw(b != 0);
                }
                Ok(0)
            }
            terminal::SIZE => {
                let (cols, rows) = tty::size();
                Ok((cols as u64) << 16 | rows as u64)
            }
            terminal::FOREGROUND => {
                let before = tty::foreground();
                if b != 0 {
                    tty::set_foreground(b as u32);
                }
                Ok(before as u64)
            }
            _ => Err(Error::Invalid),
        },
        call::POLL => {
            let file = file(a)?;
            let end = time::now().saturating_add(b.saturating_mul(1_000_000));
            process::wait(|| file.readable() || time::now() >= end)?;
            Ok(file.readable() as u64)
        }
        call::ON_INTERRUPT => {
            me().on_interrupt = a;
            Ok(0)
        }
        call::RANDOM => Ok(cpu::random() >> 1),
        call::POWER => {
            disk::close();
            if a == 1 {
                acpi::reboot();
            }
            acpi::power_off();
            println!("this machine doesn't switch itself off, you can do it now");
            cpu::stop()
        }
        _ => Err(Error::Invalid),
    }
}

fn file(fd: u64) -> Result<Rc<File>, Error> {
    me().files.get(fd as usize).cloned().flatten().ok_or(Error::BadFile)
}

fn read(
    fd: u64,
    to: u64,
    len: u64,
    f: impl Fn(&File, &mut [u8]) -> Result<usize, Error>,
) -> Result<u64, Error> {
    let file = file(fd)?;
    let mut buf = vec![0; len.min(MOST) as usize];
    let n = f(&file, &mut buf)?;
    me().space.write(to, &buf[..n])?;
    Ok(n as u64)
}

fn string(addr: u64, len: u64) -> Result<String, Error> {
    if len > LONGEST_PATH {
        return Err(Error::BadName);
    }
    let mut bytes = vec![0; len as usize];
    me().space.read(addr, &mut bytes)?;
    String::from_utf8(bytes).map_err(|_| Error::BadName)
}

/// as the program wrote it -> from the root, without dots
fn path(addr: u64, len: u64) -> Result<String, Error> {
    let path = string(addr, len)?;
    if path.is_empty() {
        return Err(Error::NotFound);
    }
    Ok(boldfs::normalize(&me().dir, &path))
}

fn write_struct<T: Copy>(to: u64, value: &T) -> Result<u64, Error> {
    let bytes = unsafe { core::slice::from_raw_parts(value as *const T as *const u8, size_of::<T>()) };
    me().space.write(to, bytes).map(|_| 0)
}

fn write_stat(to: u64, stat: Stat) -> Result<u64, Error> {
    // field by field into zeros, so that no kernel bytes leak through the gaps
    let mut clean = [0u8; size_of::<Stat>()];
    unsafe {
        let p = clean.as_mut_ptr() as *mut Stat;
        (&raw mut (*p).kind).write_unaligned(stat.kind);
        (&raw mut (*p).inode).write_unaligned(stat.inode);
        (&raw mut (*p).links).write_unaligned(stat.links);
        (&raw mut (*p).size).write_unaligned(stat.size);
        (&raw mut (*p).space).write_unaligned(stat.space);
        (&raw mut (*p).modified).write_unaligned(stat.modified);
        (&raw mut (*p).created).write_unaligned(stat.created);
    }
    me().space.write(to, &clean).map(|_| 0)
}

fn spawn(addr: u64) -> Result<u64, Error> {
    let me = me();
    let mut bytes = [0u8; size_of::<Spawn>()];
    me.space.read(addr, &mut bytes)?;
    // only numbers and pointers in there, any bytes are fine
    let s: Spawn = unsafe { core::ptr::read_unaligned(bytes.as_ptr() as *const Spawn) };
    let path = path(s.path as u64, s.path_len as u64)?;
    if s.args_len > LONGEST_ARGS {
        return Err(Error::TooBig);
    }
    let mut args: Vec<u8> = vec![0; s.args_len];
    me.space.read(s.args as u64, &mut args)?;
    let files = [file(s.files[0] as u64)?, file(s.files[1] as u64)?, file(s.files[2] as u64)?];
    let group = match s.group {
        0 => None,
        SAME_GROUP => Some(me.group),
        group => Some(group),
    };
    let pid = process::spawn(&path, &args, files, me.dir.clone(), group)?;
    if s.foreground != 0 {
        // before it runs for the first time, so that it can't miss a key
        tty::set_foreground(group.unwrap_or(pid));
    }
    Ok(pid as u64)
}
