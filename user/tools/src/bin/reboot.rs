//! reboot: writes everything to the disk and starts again

#![no_std]
#![no_main]

use rt::*;

rt::main!(main);

fn main() -> Result<(), Error> {
    sys::call(call::POWER, [1, 0, 0, 0]).map(drop)
}
