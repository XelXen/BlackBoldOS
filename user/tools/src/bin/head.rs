//! head [-n lines] [files...]: the first lines of files, 10 if you don't say how many
//!
//! head -5 is short for head -n 5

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
        head(name, wanted).about(name).unwrap_or_else(complain);
    }
    Ok(())
}

fn head(name: &str, wanted: u64) -> Result<(), Error> {
    let mut lines = io::Lines::new(fs::File::input(name)?);
    for _ in 0..wanted {
        let Some(line) = lines.next_bytes()? else { break };
        io::write(&line);
    }
    Ok(())
}
