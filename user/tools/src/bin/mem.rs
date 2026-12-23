//! mem: how much memory is free

#![no_std]
#![no_main]

use rt::*;

rt::main!(main);

fn main() -> Result<(), Error> {
    print!("{}", fs::read_text("/proc/memory")?);
    Ok(())
}
