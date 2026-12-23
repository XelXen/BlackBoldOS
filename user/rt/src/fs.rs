//! Files and directories

use crate::sys;
use abi::{call, kind, open, seek, Error, Stat};
use alloc::string::String;
use alloc::vec::Vec;
use alloc::{format, vec};

/// an open file, closed when it is dropped
pub struct File {
    pub fd: u32,
}

impl Drop for File {
    fn drop(&mut self) {
        // 0, 1 and 2 stay open until the end
        if self.fd > 2 {
            let _ = sys::close(self.fd);
        }
    }
}

impl File {
    pub fn open(path: &str) -> Result<File, Error> {
        File::with(path, open::READ)
    }

    /// a file, or what comes through the pipe for "-"
    pub fn input(path: &str) -> Result<File, Error> {
        if path == "-" {
            return Ok(File { fd: 0 });
        }
        File::open(path)
    }

    /// empty, even if there was one before
    pub fn create(path: &str) -> Result<File, Error> {
        File::with(path, open::WRITE | open::CREATE | open::TRUNCATE)
    }

    /// everything goes to its end
    pub fn append(path: &str) -> Result<File, Error> {
        File::with(path, open::WRITE | open::CREATE | open::APPEND)
    }

    pub fn with(path: &str, flags: u64) -> Result<File, Error> {
        sys::open(path, flags).map(|fd| File { fd })
    }

    pub fn read(&self, buf: &mut [u8]) -> Result<usize, Error> {
        sys::read(self.fd, buf)
    }

    pub fn write_all(&self, mut data: &[u8]) -> Result<(), Error> {
        while !data.is_empty() {
            match sys::write(self.fd, data)? {
                0 => return Err(Error::NoSpace),
                n => data = &data[n..],
            }
        }
        Ok(())
    }

    /// everything that is still to come
    pub fn read_all(&self) -> Result<Vec<u8>, Error> {
        let size = self.stat().map_or(0, |s| s.size as usize);
        let mut data = vec![0; size + 1];
        let mut len = 0;
        loop {
            match self.read(&mut data[len..])? {
                0 => break,
                n => len += n,
            }
            if len == data.len() {
                data.resize((len * 2).max(4096), 0);
            }
        }
        data.truncate(len);
        Ok(data)
    }

    pub fn stat(&self) -> Result<Stat, Error> {
        sys::stat_fd(self.fd)
    }

    pub fn seek(&self, to: u64) -> Result<u64, Error> {
        sys::seek(self.fd, to as i64, seek::START)
    }

    pub fn is_terminal(&self) -> bool {
        self.stat().is_ok_and(|s| s.kind == kind::TERMINAL)
    }
}

pub fn read(path: &str) -> Result<Vec<u8>, Error> {
    File::open(path)?.read_all()
}

/// bytes that aren't valid text become question marks
pub fn read_text(path: &str) -> Result<String, Error> {
    read(path).map(text)
}

pub fn text(bytes: Vec<u8>) -> String {
    String::from_utf8(bytes).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
}

pub fn write(path: &str, data: &[u8]) -> Result<(), Error> {
    File::create(path)?.write_all(data)
}

/// after this there is either the old file or the new one, no matter when the power
/// goes out. never half of it
pub fn replace(path: &str, data: &[u8]) -> Result<(), Error> {
    // nobody else would call a file like that
    let dir = &path[..path.rfind('/').map_or(0, |slash| slash + 1)];
    let temporary = format!("{dir}.new-{}", crate::process::id());
    let result = write(&temporary, data).and_then(|_| rename(&temporary, path)).and_then(|_| sys::sync());
    if result.is_err() {
        let _ = remove(&temporary);
    }
    result
}

pub struct Entry {
    pub name: String,
    pub kind: u8,
}

/// what is in a directory, sorted by name
pub fn list(path: &str) -> Result<Vec<Entry>, Error> {
    let dir = File::open(path)?;
    let mut entries = Vec::new();
    let mut buf = vec![0; 16 * 1024];
    loop {
        let len = sys::list(dir.fd, &mut buf)?;
        if len == 0 {
            break;
        }
        let mut rest = &buf[..len];
        while let [kind, len, tail @ ..] = rest {
            let (name, tail) = tail.split_at(*len as usize);
            entries.push(Entry { name: String::from_utf8_lossy(name).into_owned(), kind: *kind });
            rest = tail;
        }
    }
    entries.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(entries)
}

pub fn stat(path: &str) -> Result<Stat, Error> {
    sys::stat(path)
}

/// calls `f` for this path and everything below it, with how deep it is
pub fn walk(path: &str, deep: usize, f: &mut dyn FnMut(&str, usize, &Stat)) -> Result<(), String> {
    let stat = stat(path).map_err(|e| format!("{path}: {e}"))?;
    f(path, deep, &stat);
    // these are made up, and /proc would list the pipes that we read from
    if stat.kind == kind::DIR && !(deep > 0 && matches!(path, "/dev" | "/proc")) {
        for entry in list(path).map_err(|e| format!("{path}: {e}"))? {
            walk(&join(path, &entry.name), deep + 1, f)?;
        }
    }
    Ok(())
}

pub fn is_dir(path: &str) -> bool {
    stat(path).is_ok_and(|s| s.kind == kind::DIR)
}

pub fn make_dir(path: &str) -> Result<(), Error> {
    sys::with_path(call::MAKE_DIR, path)
}

pub fn remove(path: &str) -> Result<(), Error> {
    sys::with_path(call::REMOVE, path)
}

pub fn remove_dir(path: &str) -> Result<(), Error> {
    sys::with_path(call::REMOVE_DIR, path)
}

pub fn rename(from: &str, to: &str) -> Result<(), Error> {
    sys::with_paths(call::RENAME, from, to)
}

pub fn link(old: &str, new: &str) -> Result<(), Error> {
    sys::with_paths(call::LINK, old, new)
}

pub fn change_dir(path: &str) -> Result<(), Error> {
    sys::with_path(call::CHANGE_DIR, path)
}

pub fn current_dir() -> String {
    let mut buf = vec![0; 4096];
    let len = sys::current_dir(&mut buf).unwrap_or(0);
    buf.truncate(len);
    text(buf)
}

/// from the root, without . and .. on the way
pub fn full_path(path: &str) -> String {
    let here = if path.starts_with('/') { String::new() } else { current_dir() };
    let mut parts: Vec<&str> = Vec::new();
    for part in here.split('/').chain(path.split('/')) {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            _ => parts.push(part),
        }
    }
    format!("/{}", parts.join("/"))
}

/// a name in a directory
pub fn join(dir: &str, name: &str) -> String {
    match dir {
        "" | "." => name.into(),
        _ if dir.ends_with('/') => format!("{dir}{name}"),
        _ => format!("{dir}/{name}"),
    }
}

/// what comes after the last slash
pub fn file_name(path: &str) -> &str {
    let path = path.trim_end_matches('/');
    path.rsplit('/').next().unwrap_or(path)
}
