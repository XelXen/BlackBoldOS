//! tail [-n lines] [files...]: the last lines of files, 10 if you don't say how many
//!
//! tail -5 is short for tail -n 5

#![no_std]
#![no_main]

use rt::*;

rt::main!(main);

fn main() -> Result<(), String> {
    let options = options("n:#")?;
    let wanted = options.number('n')?.or(options.number('#')?).unwrap_or(10);
    let names = options.inputs();
    for name in &names {
        if names.len() > 1 {
            println!("== {name}");
        }
        tail(name, wanted as usize).about(name).unwrap_or_else(complain);
    }
    Ok(())
}

fn tail(name: &str, wanted: usize) -> Result<(), Error> {
    let data = fs::File::input(name)?.read_all()?;
    // the line break at the very end doesn't start another line
    let text = data.strip_suffix(b"\n").unwrap_or(&data);
    let breaks = text.iter().enumerate().rev().filter(|(_, b)| **b == b'\n');
    let start = match wanted {
        0 => data.len(),
        n => breaks.map(|(i, _)| i + 1).nth(n - 1).unwrap_or(0),
    };
    io::write(&data[start..]);
    Ok(())
}
