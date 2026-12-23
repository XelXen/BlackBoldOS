//! ln file name: gives a file a second name
//!
//! Both names are the same file then, it only goes away when the last one is removed.

#![no_std]
#![no_main]

use rt::*;

rt::main!(main);

fn main() -> Result<(), String> {
    let [file, name] = args()[1..] else { return Err("I need a file and a new name for it".into()) };
    let name = if fs::is_dir(name) { fs::join(name, fs::file_name(file)) } else { name.to_string() };
    fs::link(file, &name).about(&name)
}
