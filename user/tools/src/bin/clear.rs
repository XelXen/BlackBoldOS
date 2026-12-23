//! clear: an empty screen

#![no_std]
#![no_main]

use rt::print;

rt::main!(main);

fn main() {
    print!("\x1b[H\x1b[2J\x1b[3J");
}
