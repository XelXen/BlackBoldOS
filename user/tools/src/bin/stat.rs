//! stat files...: size, dates and other things about files

#![no_std]
#![no_main]

use rt::time::Date;
use rt::*;

rt::main!(main);

fn main() -> Result<(), String> {
    let names = &args()[1..];
    if names.is_empty() {
        return Err("which file?".into());
    }
    for name in names {
        show(name).unwrap_or_else(complain);
    }
    Ok(())
}

fn show(name: &str) -> Result<(), String> {
    let s = fs::stat(name).about(name)?;
    let kind = match s.kind {
        kind::DIR => "directory",
        kind::DEVICE | kind::TERMINAL => "device",
        kind::PIPE => "pipe",
        _ => "file",
    };
    println!("{name}: {kind}");
    println!("  size      {} bytes, {} KiB on the disk", s.size, s.space / 1024);
    if s.inode != 0 {
        println!("  inode     {}, {} name{}", s.inode, s.links, if s.links == 1 { "" } else { "s" });
        println!("  changed   {}", Date::new(s.modified));
        println!("  created   {}", Date::new(s.created));
    }
    Ok(())
}
