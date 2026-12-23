//! mv from... to: gives files a new name or moves them
//!
//! If `to` is a directory, they go in there. A file that is there already gets replaced.

#![no_std]
#![no_main]

use rt::*;

rt::main!(main);

fn main() -> Result<(), String> {
    let options = options("")?;
    let [from @ .., to] = &options.rest[..] else { return Err("what should I move, and where to?".into()) };
    if from.is_empty() || from.len() > 1 && !fs::is_dir(to) {
        return Err(format!("{to}: {}", if from.is_empty() { "and where to?" } else { "not a directory" }));
    }
    for from in from {
        let to = if fs::is_dir(to) { fs::join(to, fs::file_name(from)) } else { to.to_string() };
        fs::rename(from, &to).map_err(|e| format!("{from} to {to}: {e}")).unwrap_or_else(complain);
    }
    Ok(())
}
