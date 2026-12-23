//! echo [-n] [words...]: prints the words
//!
//!   -n   without a line break at the end

#![no_std]
#![no_main]

use rt::{args, print, println};

rt::main!(main);

fn main() {
    let args = args();
    let (words, end) = match args[1..] {
        ["-n", ..] => (&args[2..], false),
        _ => (&args[1..], true),
    };
    print!("{}", words.join(" "));
    if end {
        println!();
    }
}
