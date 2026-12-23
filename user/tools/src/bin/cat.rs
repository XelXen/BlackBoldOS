//! cat [-n] [files...]: prints files one after the other
//!
//!   -n   with line numbers

#![no_std]
#![no_main]

use rt::*;

rt::main!(main);

fn main() -> Result<(), String> {
    let options = options("n")?;
    let mut number = 0;
    for name in options.inputs() {
        let result = if options.has('n') { numbered(name, &mut number) } else { copy(name) };
        if let Err(e) = result {
            complain(format!("{name}: {e}"));
        }
    }
    Ok(())
}

fn copy(name: &str) -> Result<(), Error> {
    let file = fs::File::input(name)?;
    let mut buf = vec![0; 64 * 1024];
    loop {
        match file.read(&mut buf)? {
            0 => return Ok(()),
            n => io::write(&buf[..n]),
        }
    }
}

fn numbered(name: &str, number: &mut usize) -> Result<(), Error> {
    let mut lines = io::Lines::new(fs::File::input(name)?);
    while let Some(line) = lines.next_line()? {
        *number += 1;
        println!("{number:5}  {line}");
    }
    Ok(())
}
