//! version: which version of BlackBoldOS this is

#![no_std]
#![no_main]

use rt::*;

rt::main!(main);

fn main() -> Result<(), Error> {
    print!("{}", fs::read_text("/proc/version")?);
    Ok(())
}
