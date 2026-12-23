//! sort [-rnu] [files...]: sorts lines
//!
//!   -r   the other way round
//!   -n   by the number at the start of the line
//!   -u   equal lines only once

#![no_std]
#![no_main]

use rt::*;

rt::main!(main);

fn main() -> Result<(), String> {
    let options = options("rnu")?;
    let mut lines = Vec::new();
    for name in options.inputs() {
        let mut file = io::Lines::new(fs::File::input(name).about(name)?);
        while let Some(line) = file.next_line().about(name)? {
            lines.push(line);
        }
    }
    if options.has('n') {
        lines.sort_by_cached_key(|line| number(line));
    } else {
        lines.sort();
    }
    if options.has('u') {
        lines.dedup();
    }
    if options.has('r') {
        lines.reverse();
    }
    lines.iter().for_each(|line| println!("{line}"));
    Ok(())
}

/// sign and size in one, decimals count up to nine digits
fn number(line: &str) -> i128 {
    let line = line.trim_start();
    let (negative, digits) = line.strip_prefix('-').map_or((false, line), |rest| (true, rest));
    let mut value = 0i128;
    let mut decimals = None;
    for c in digits.chars() {
        match (c.to_digit(10), decimals) {
            (Some(_), Some(9)) => {}
            (Some(d), _) if value < i128::MAX / 100_000_000_000 => {
                value = value * 10 + d as i128;
                decimals = decimals.map(|n| n + 1);
            }
            (None, None) if c == '.' => decimals = Some(0),
            _ => break,
        }
    }
    value *= 10i128.pow(9 - decimals.unwrap_or(0));
    if negative {
        -value
    } else {
        value
    }
}
