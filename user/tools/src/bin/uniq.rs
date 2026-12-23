//! uniq [-c] [file]: equal lines that follow each other only once
//!
//!   -c   and how many there were

#![no_std]
#![no_main]

use rt::*;

rt::main!(main);

fn main() -> Result<(), String> {
    let options = options("c")?;
    let name = options.inputs()[0];
    let mut lines = io::Lines::new(fs::File::input(name).about(name)?);
    let mut last: Option<(String, usize)> = None;
    loop {
        let line = lines.next_line().about(name)?;
        match (&mut last, &line) {
            (Some((text, count)), Some(line)) if text == line => {
                *count += 1;
                continue;
            }
            (Some((text, count)), _) if options.has('c') => println!("{count:7} {text}"),
            (Some((text, _)), _) => println!("{text}"),
            _ => {}
        }
        let Some(line) = line else { return Ok(()) };
        last = Some((line, 1));
    }
}
