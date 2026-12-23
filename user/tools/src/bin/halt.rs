//! halt: writes everything to the disk and switches the machine off

#![no_std]
#![no_main]

use rt::*;

rt::main!(main);

fn main() -> Result<(), Error> {
    println!("bye");
    io::flush();
    sys::call(call::POWER, [0; 4]).map(drop)
}
