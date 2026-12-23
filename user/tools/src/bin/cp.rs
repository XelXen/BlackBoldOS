//! cp [-r] from... to: copies files
//!
//!   -r   directories too, with everything in them
//!
//! If `to` is a directory, the copies go in there.

#![no_std]
#![no_main]

use rt::*;

rt::main!(main);

fn main() -> Result<(), String> {
    let options = options("r")?;
    let [from @ .., to] = &options.rest[..] else { return Err("what should I copy, and where to?".into()) };
    if from.is_empty() || from.len() > 1 && !fs::is_dir(to) {
        return Err(format!("{to}: {}", if from.is_empty() { "and where to?" } else { "not a directory" }));
    }
    for from in from {
        let to = if fs::is_dir(to) { fs::join(to, fs::file_name(from)) } else { to.to_string() };
        copy(from, &to, options.has('r')).unwrap_or_else(complain);
    }
    Ok(())
}

fn copy(from: &str, to: &str, directories: bool) -> Result<(), String> {
    let source = fs::File::open(from).about(from)?;
    let stat = source.stat().about(from)?;
    if stat.kind == kind::DIR {
        if !directories {
            return Err(format!("{from}: is a directory, use -r"));
        }
        if !fs::is_dir(to) {
            fs::make_dir(to).about(to)?;
        }
        let new = fs::stat(to).about(to)?.inode;
        for entry in fs::list(from).about(from)? {
            let path = fs::join(from, &entry.name);
            // a copy inside of itself would never end
            if fs::stat(&path).is_ok_and(|s| s.inode != new || s.kind != kind::DIR) {
                copy(&path, &fs::join(to, &entry.name), true)?;
            }
        }
        return Ok(());
    }
    if fs::stat(to).is_ok_and(|s| s.inode == stat.inode && s.inode != 0) {
        return Err(format!("{from} and {to} are the same file"));
    }
    let target = fs::File::create(to).about(to)?;
    let mut buf = vec![0; 256 * 1024];
    loop {
        match source.read(&mut buf).about(from)? {
            0 => return Ok(()),
            n => target.write_all(&buf[..n]).about(to)?,
        }
    }
}
