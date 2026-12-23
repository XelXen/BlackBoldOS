//! log: what the kernel had to say since it was started

#![no_std]
#![no_main]

use rt::*;

rt::main!(main);

fn main() -> Result<(), Error> {
    print!("{}", fs::read_text("/proc/log")?);
    Ok(())
}
