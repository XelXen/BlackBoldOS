//! yes [words...]: says yes until somebody stops it

#![no_std]
#![no_main]

use rt::*;

rt::main!(main);

fn main() {
    let args = args();
    let line = if args.len() > 1 { args[1..].join(" ") } else { "y".into() };
    loop {
        println!("{line}");
    }
}
