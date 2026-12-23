//! uptime: how long the machine has been running

#![no_std]
#![no_main]

use rt::*;

rt::main!(main);

fn main() {
    let s = time::uptime() / 1_000_000_000;
    let (days, hours, minutes) = (s / 86400, s / 3600 % 24, s / 60 % 60);
    if days > 0 {
        print!("{days} days, ");
    }
    println!("{hours}:{minutes:02}:{:02}", s % 60);
}
