//! about: what this is

#![no_std]
#![no_main]

use rt::println;

rt::main!(main);

fn main() {
    println!("BlackBoldOS v{}", env!("CARGO_PKG_VERSION"));
    println!("a small 64-bit operating system, written from scratch in rust");
    println!("https://github.com/XelXen/BlackBoldOS");
}
