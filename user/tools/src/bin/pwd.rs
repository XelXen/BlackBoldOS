//! pwd: the directory you are in

#![no_std]
#![no_main]

use rt::{fs, println};

rt::main!(main);

fn main() {
    println!("{}", fs::current_dir());
}
