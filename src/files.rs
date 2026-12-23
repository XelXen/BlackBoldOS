// everything that a program can open: files on the disk, the terminal, pipes, and
// the ones in /dev and /proc that only exist in here

use crate::{cpu, disk, log, mem, pci, process, screen, time, tty, VERSION};
use abi::{kind, open, seek, Error, Stat};
use alloc::collections::VecDeque;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;
use alloc::{format, vec};
use boldfs::{Kind, ROOT};
use core::cell::{Cell, RefCell};

const PIPE: usize = 64 * 1024;

pub enum File {
    Terminal,
    Null,
    Zero,
    Random,
    Disk {
        inode: u32,
        at: Cell<u64>,
        flags: u64,
    },
    /// contents made up when it was opened
    Text {
        text: Vec<u8>,
        at: Cell<usize>,
    },
    Dir {
        inode: Option<u32>,
        entries: RefCell<Vec<u8>>,
        next: Cell<Option<u64>>,
    },
    Read(Rc<Pipe>),
    Write(Rc<Pipe>),
}

pub struct Pipe {
    data: RefCell<VecDeque<u8>>,
    readers: Cell<usize>,
    writers: Cell<usize>,
}

impl Drop for File {
    fn drop(&mut self) {
        match self {
            File::Disk { inode, .. } | File::Dir { inode: Some(inode), .. } => {
                let _ = disk::with(|fs| fs.close(*inode));
            }
            File::Read(pipe) => pipe.readers.set(pipe.readers.get() - 1),
            File::Write(pipe) => pipe.writers.set(pipe.writers.get() - 1),
            _ => {}
        }
    }
}

type Made = fn() -> String;
const PROC: [(&str, Made); 8] = [
    ("disk", disk::describe),
    ("log", log::text),
    ("memory", mem::report),
    ("pci", pci::describe),
    ("processes", process::describe),
    ("screen", screen::describe),
    ("uptime", || format!("{}\n", time::now() / 1_000_000_000)),
    ("version", || format!("BlackBoldOS v{VERSION}\n")),
];
type Opened = fn() -> File;
const DEV: [(&str, Opened); 4] = [
    ("null", || File::Null),
    ("random", || File::Random),
    ("tty", || File::Terminal),
    ("zero", || File::Zero),
];

/// what a path means. disk is everything that isn't special
enum Place {
    Disk,
    Dev,
    Proc,
    Device(usize),
    Made(usize),
}

fn place(path: &str) -> Result<Place, Error> {
    Ok(match (path, path.strip_prefix("/dev/"), path.strip_prefix("/proc/")) {
        ("/dev", ..) => Place::Dev,
        ("/proc", ..) => Place::Proc,
        (_, Some(name), _) => Place::Device(DEV.iter().position(|d| d.0 == name).ok_or(Error::NotFound)?),
        (_, _, Some(name)) => Place::Made(PROC.iter().position(|p| p.0 == name).ok_or(Error::NotFound)?),
        _ => Place::Disk,
    })
}

/// for things that only make sense on the disk
fn on_disk(path: &str) -> Result<(), Error> {
    match place(path) {
        Ok(Place::Disk) => Ok(()),
        _ => Err(Error::NotAllowed),
    }
}

fn error(e: boldfs::Error) -> Error {
    use boldfs::Error as E;
    match e {
        E::NotFound => Error::NotFound,
        E::Exists => Error::Exists,
        E::NotDir => Error::NotDir,
        E::IsDir => Error::IsDir,
        E::NotEmpty => Error::NotEmpty,
        E::NoSpace => Error::NoSpace,
        E::BadName | E::NameTooLong => Error::BadName,
        E::TooBig => Error::TooBig,
        E::Root => Error::NotAllowed,
        E::IntoItself => Error::IntoItself,
        E::Io => Error::Io,
        E::Corrupt(_) | E::NotBoldFs => Error::Damaged,
    }
}

fn entry(out: &mut Vec<u8>, kind: u8, name: &str) {
    out.extend([kind, name.len() as u8]);
    out.extend(name.as_bytes());
}

fn kind_of(k: Kind) -> u8 {
    match k {
        Kind::File => kind::FILE,
        Kind::Dir => kind::DIR,
    }
}

impl File {
    pub fn open(path: &str, flags: u64) -> Result<File, Error> {
        let virtual_dir = |entries: Vec<u8>| {
            if flags & open::WRITE != 0 {
                return Err(Error::IsDir);
            }
            Ok(File::Dir { inode: None, entries: RefCell::new(entries), next: Cell::new(None) })
        };
        match place(path)? {
            Place::Device(i) => Ok(DEV[i].1()),
            Place::Made(_) if flags & open::WRITE != 0 => Err(Error::NotAllowed),
            Place::Made(i) => Ok(File::Text { text: PROC[i].1().into_bytes(), at: Cell::new(0) }),
            Place::Dev => {
                let mut entries = Vec::new();
                DEV.iter().for_each(|d| entry(&mut entries, kind::DEVICE, d.0));
                virtual_dir(entries)
            }
            Place::Proc => {
                let mut entries = Vec::new();
                PROC.iter().for_each(|p| entry(&mut entries, kind::FILE, p.0));
                virtual_dir(entries)
            }
            Place::Disk => disk::with(|fs| {
                let inode = match fs.lookup(path) {
                    Ok(_) if flags & open::NEW != 0 => return Err(boldfs::Error::Exists),
                    Err(boldfs::Error::NotFound) if flags & open::CREATE != 0 => fs.create(path)?,
                    found => found?,
                };
                let stat = fs.stat(inode)?;
                if stat.kind == Kind::Dir {
                    if flags & open::WRITE != 0 {
                        return Err(boldfs::Error::IsDir);
                    }
                    fs.open(inode);
                    let mut entries = Vec::new();
                    if inode == ROOT {
                        entry(&mut entries, kind::DIR, "dev");
                        entry(&mut entries, kind::DIR, "proc");
                    }
                    return Ok(File::Dir {
                        inode: Some(inode),
                        entries: RefCell::new(entries),
                        next: Cell::new(Some(0)),
                    });
                }
                if flags & open::TRUNCATE != 0 && stat.size > 0 {
                    fs.truncate(inode, 0)?;
                }
                fs.open(inode);
                Ok(File::Disk { inode, at: Cell::new(0), flags })
            })
            .map_err(error),
        }
    }

    pub fn pipe() -> (File, File) {
        let (readers, writers) = (Cell::new(1), Cell::new(1));
        let pipe = Rc::new(Pipe { data: RefCell::new(VecDeque::new()), readers, writers });
        (File::Read(pipe.clone()), File::Write(pipe))
    }

    /// can read() answer right away?
    pub fn readable(&self) -> bool {
        match self {
            File::Terminal => tty::readable(),
            File::Read(pipe) => !pipe.data.borrow().is_empty() || pipe.writers.get() == 0,
            _ => true,
        }
    }

    pub fn read(&self, buf: &mut [u8]) -> Result<usize, Error> {
        match self {
            File::Terminal => tty::read(buf),
            File::Null => Ok(0),
            File::Zero => Ok(buf.len()), // it is all zeros already
            File::Random => {
                buf.chunks_mut(8).for_each(|c| c.copy_from_slice(&cpu::random().to_le_bytes()[..c.len()]));
                Ok(buf.len())
            }
            File::Disk { inode, at, flags } => {
                if flags & open::READ == 0 {
                    return Err(Error::BadFile);
                }
                let n = disk::with(|fs| fs.read(*inode, at.get(), buf)).map_err(error)?;
                at.set(at.get() + n as u64);
                Ok(n)
            }
            File::Text { text, at } => {
                let rest = &text[at.get().min(text.len())..];
                let n = rest.len().min(buf.len());
                buf[..n].copy_from_slice(&rest[..n]);
                at.set(at.get() + n);
                Ok(n)
            }
            File::Dir { .. } => Err(Error::IsDir),
            File::Read(pipe) => {
                process::wait(|| self.readable())?;
                let mut data = pipe.data.borrow_mut();
                let n = data.len().min(buf.len());
                for (to, from) in buf.iter_mut().zip(data.drain(..n)) {
                    *to = from;
                }
                Ok(n)
            }
            File::Write(_) => Err(Error::BadFile),
        }
    }

    pub fn write(&self, data: &[u8]) -> Result<usize, Error> {
        match self {
            File::Terminal => {
                tty::write(data);
                Ok(data.len())
            }
            File::Null | File::Zero | File::Random => Ok(data.len()),
            File::Disk { inode, at, flags } => {
                if flags & open::WRITE == 0 {
                    return Err(Error::BadFile);
                }
                let n = disk::with(|fs| {
                    if flags & open::APPEND != 0 {
                        at.set(fs.stat(*inode)?.size);
                    }
                    fs.write(*inode, at.get(), data)
                });
                let n = n.map_err(error)?;
                at.set(at.get() + n as u64);
                Ok(n)
            }
            File::Dir { .. } => Err(Error::IsDir),
            File::Text { .. } | File::Read(_) => Err(Error::BadFile),
            File::Write(pipe) => {
                let mut done = 0;
                while done < data.len() {
                    let room = || PIPE - pipe.data.borrow().len();
                    let waited = process::wait(|| room() > 0 || pipe.readers.get() == 0);
                    if pipe.readers.get() == 0 {
                        return Err(Error::BrokenPipe);
                    }
                    if waited.is_err() {
                        return if done > 0 { Ok(done) } else { Err(Error::Interrupted) };
                    }
                    let n = room().min(data.len() - done);
                    pipe.data.borrow_mut().extend(&data[done..done + n]);
                    done += n;
                }
                Ok(done)
            }
        }
    }

    pub fn seek(&self, offset: i64, from: u64) -> Result<u64, Error> {
        let (at, size) = match self {
            File::Disk { inode, at, .. } => (at.get(), disk::with(|fs| fs.stat(*inode)).map_err(error)?.size),
            File::Text { text, at } => (at.get() as u64, text.len() as u64),
            File::Dir { .. } => return Err(Error::IsDir),
            _ => return Err(Error::Invalid),
        };
        let base = match from {
            seek::START => 0,
            seek::HERE => at,
            seek::END => size,
            _ => return Err(Error::Invalid),
        };
        let new = base.checked_add_signed(offset).ok_or(Error::Invalid)?;
        match self {
            File::Disk { at, .. } => at.set(new),
            File::Text { at, .. } => at.set(new as usize),
            _ => {}
        }
        Ok(new)
    }

    /// whole directory entries, as many as fit
    pub fn list(&self, buf: &mut [u8]) -> Result<usize, Error> {
        let File::Dir { inode, entries, next } = self else { return Err(Error::NotDir) };
        let mut entries = entries.borrow_mut();
        while let (true, Some(at), Some(inode)) = (entries.is_empty(), next.get(), inode) {
            let (found, then) = disk::with(|fs| fs.list(*inode, at)).map_err(error)?;
            next.set(then);
            found.iter().for_each(|e| entry(&mut entries, kind_of(e.kind), &e.name));
        }
        let mut len = 0;
        while len < entries.len() {
            let end = len + 2 + entries[len + 1] as usize;
            if end > buf.len() {
                break;
            }
            len = end;
        }
        if len == 0 && !entries.is_empty() {
            return Err(Error::Invalid); // no room for even one
        }
        buf[..len].copy_from_slice(&entries[..len]);
        entries.drain(..len);
        Ok(len)
    }

    pub fn stat(&self) -> Result<Stat, Error> {
        match self {
            File::Disk { inode, .. } | File::Dir { inode: Some(inode), .. } => stat_inode(*inode),
            File::Text { text, .. } => Ok(Stat { size: text.len() as u64, ..simple(kind::FILE) }),
            File::Dir { .. } => Ok(simple(kind::DIR)),
            File::Terminal => Ok(simple(kind::TERMINAL)),
            File::Read(_) | File::Write(_) => Ok(simple(kind::PIPE)),
            File::Null | File::Zero | File::Random => Ok(simple(kind::DEVICE)),
        }
    }

    pub fn truncate(&self, size: u64) -> Result<(), Error> {
        match self {
            File::Disk { inode, flags, .. } if flags & open::WRITE != 0 => {
                disk::with(|fs| fs.truncate(*inode, size)).map_err(error)
            }
            _ => Err(Error::BadFile),
        }
    }
}

fn simple(kind: u8) -> Stat {
    Stat { kind, links: 1, modified: time::unix_ms(), ..Stat::default() }
}

fn stat_inode(inode: u32) -> Result<Stat, Error> {
    let s = disk::with(|fs| fs.stat(inode)).map_err(error)?;
    Ok(Stat {
        kind: kind_of(s.kind),
        inode,
        links: s.links as u32,
        size: s.size,
        space: s.blocks as u64 * boldfs::BLOCK as u64,
        modified: s.mtime,
        created: s.created,
    })
}

pub fn stat(path: &str) -> Result<Stat, Error> {
    match place(path)? {
        Place::Disk => stat_inode(disk::with(|fs| fs.lookup(path)).map_err(error)?),
        Place::Dev | Place::Proc => Ok(simple(kind::DIR)),
        Place::Device(_) => Ok(simple(kind::DEVICE)),
        Place::Made(_) => Ok(simple(kind::FILE)),
    }
}

pub fn read_all(path: &str) -> Result<Vec<u8>, Error> {
    on_disk(path)?;
    disk::with(|fs| {
        let inode = fs.lookup(path)?;
        let mut data = vec![0; fs.stat(inode)?.size as usize];
        fs.read(inode, 0, &mut data)?;
        Ok(data)
    })
    .map_err(error)
}

pub fn make_dir(path: &str) -> Result<(), Error> {
    if matches!(place(path), Ok(Place::Dev | Place::Proc)) {
        return Err(Error::Exists);
    }
    on_disk(path)?;
    disk::with(|fs| fs.mkdir(path)).map_err(error).map(|_| ())
}

pub fn remove(path: &str) -> Result<(), Error> {
    on_disk(path)?;
    disk::with(|fs| fs.unlink(path)).map_err(error)
}

pub fn remove_dir(path: &str) -> Result<(), Error> {
    on_disk(path)?;
    disk::with(|fs| fs.rmdir(path)).map_err(error)
}

pub fn rename(from: &str, to: &str) -> Result<(), Error> {
    on_disk(from)?;
    on_disk(to)?;
    disk::with(|fs| fs.rename(from, to)).map_err(error)
}

pub fn link(old: &str, new: &str) -> Result<(), Error> {
    on_disk(old)?;
    on_disk(new)?;
    disk::with(|fs| fs.link(old, new)).map_err(error)
}

pub fn sync() -> Result<(), Error> {
    disk::commit().map_err(error)
}
