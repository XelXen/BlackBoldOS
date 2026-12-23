//! rm [-rf] files...: removes files, for good
//!
//!   -r   directories too, with everything in them
//!   -f   no error if a file doesn't exist

#![no_std]
#![no_main]

use rt::*;

rt::main!(main);

fn main() -> Result<(), String> {
    let options = options("rf")?;
    if options.rest.is_empty() && !options.has('f') {
        return Err("which file?".into());
    }
    for name in &options.rest {
        if options.has('f') && fs::stat(name) == Err(Error::NotFound) {
            continue;
        }
        remove(name, options.has('r')).unwrap_or_else(complain);
    }
    Ok(())
}

fn remove(path: &str, directories: bool) -> Result<(), String> {
    if !fs::is_dir(path) {
        return fs::remove(path).about(path);
    }
    if !directories {
        return Err(format!("{path}: is a directory, use -r"));
    }
    for entry in fs::list(path).about(path)? {
        remove(&fs::join(path, &entry.name), true)?;
    }
    fs::remove_dir(path).about(path)
}
