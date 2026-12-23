//! wc [-lwc] [files...]: counts lines, words and bytes
//!
//!   -l   only the lines
//!   -w   only the words
//!   -c   only the bytes

#![no_std]
#![no_main]

use rt::*;

rt::main!(main);

fn main() -> Result<(), String> {
    let options = options("lwc")?;
    let all = !"lwc".chars().any(|c| options.has(c));
    let print = |counts: [usize; 3], name: &str| {
        for (count, letter) in counts.iter().zip("lwc".chars()) {
            if options.has(letter) || all {
                print!("{count:8}");
            }
        }
        println!("{}{name}", if name.is_empty() { "" } else { "  " });
    };
    let mut sum = [0; 3];
    let names = options.inputs();
    for name in &names {
        match count(name) {
            Ok(counts) => {
                sum.iter_mut().zip(counts).for_each(|(s, n)| *s += n);
                print(counts, if *name == "-" { "" } else { name });
            }
            Err(e) => complain(format!("{name}: {e}")),
        }
    }
    if names.len() > 1 {
        print(sum, "all of them");
    }
    Ok(())
}

fn count(name: &str) -> Result<[usize; 3], Error> {
    let file = fs::File::input(name)?;
    let mut buf = vec![0; 64 * 1024];
    let (mut lines, mut words, mut bytes) = (0, 0, 0);
    let mut in_word = false;
    loop {
        let len = file.read(&mut buf)?;
        if len == 0 {
            return Ok([lines, words, bytes]);
        }
        bytes += len;
        for b in &buf[..len] {
            lines += (*b == b'\n') as usize;
            let letter = !b.is_ascii_whitespace();
            words += (letter && !in_word) as usize;
            in_word = letter;
        }
    }
}
