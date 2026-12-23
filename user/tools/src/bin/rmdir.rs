//! rmdir dirs...: removes empty directories

#![no_std]
#![no_main]

use rt::*;

rt::main!(main);

fn main() -> Result<(), String> {
    let options = options("")?;
    if options.rest.is_empty() {
        return Err("which directory?".into());
    }
    options.rest.iter().for_each(|name| fs::remove_dir(name).about(name).unwrap_or_else(complain));
    Ok(())
}
