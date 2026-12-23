//! date: date and time, in UTC

#![no_std]
#![no_main]

use rt::*;

rt::main!(main);

fn main() {
    println!("{} UTC", time::Date::new(time::now()));
}
