//! du [-s] [files...]: how much of the disk files and directories take
//!
//!   -s   only the sum for each one, not for everything in it

#![no_std]
#![no_main]

use rt::*;

rt::main!(main);

fn main() -> Result<(), String> {
    let options = options("s")?;
    let names = if options.rest.is_empty() { vec!["."] } else { options.rest.clone() };
    for name in names {
        sum(name, options.has('s'), true).map(drop).unwrap_or_else(complain);
    }
    Ok(())
}

fn sum(path: &str, short: bool, top: bool) -> Result<u64, String> {
    let stat = fs::stat(path).about(path)?;
    let mut space = stat.space;
    if stat.kind == kind::DIR && (top || !matches!(path, "/dev" | "/proc")) {
        for entry in fs::list(path).about(path)? {
            space += sum(&fs::join(path, &entry.name), short, false)?;
        }
    }
    if top || !short && stat.kind == kind::DIR {
        println!("{:8} KiB  {path}", space / 1024);
    }
    Ok(space)
}
