//! sync: writes everything to the disk right now
//!
//! It happens by itself after a second, this is for the impatient.

#![no_std]
#![no_main]

use rt::*;

rt::main!(main);

fn main() -> Result<(), Error> {
    sys::sync()
}
