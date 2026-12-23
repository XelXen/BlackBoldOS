//! seq [first] last: counts

#![no_std]
#![no_main]

use rt::*;

rt::main!(main);

fn main() -> Result<(), String> {
    let number = |s: &str| s.parse::<i64>().map_err(|_| format!("'{s}' is not a number"));
    let (first, last) = match args()[1..] {
        [last] => (1, number(last)?),
        [first, last] => (number(first)?, number(last)?),
        _ => return Err("up to which number?".into()),
    };
    (first..=last).for_each(|n| println!("{n}"));
    Ok(())
}
