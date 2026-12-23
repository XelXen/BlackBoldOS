//! hexdump [-n bytes] [file]: the bytes of a file as numbers and letters

#![no_std]
#![no_main]

use rt::*;

rt::main!(main);

fn main() -> Result<(), String> {
    let options = options("n:")?;
    let name = options.inputs()[0];
    let file = fs::File::input(name).about(name)?;
    let mut left = options.number('n')?.unwrap_or(u64::MAX);
    let mut row = [0u8; 16];
    let mut at = 0;
    while left > 0 {
        // pipes may give less than a whole row at once
        let mut len = 0;
        while len < row.len().min(left as usize) {
            match file.read(&mut row[len..]).about(name)? {
                0 => break,
                n => len += n,
            }
        }
        len = len.min(left as usize);
        if len == 0 {
            break;
        }
        print!("{at:08x} ");
        for i in 0..16 {
            let gap = if i % 8 == 0 { " " } else { "" };
            match row[..len].get(i) {
                Some(b) => print!("{gap}{b:02x} "),
                None => print!("{gap}   "),
            }
        }
        let text: String =
            row[..len].iter().map(|b| if (32..127).contains(b) { *b as char } else { '.' }).collect();
        println!(" {text}");
        at += len;
        left -= len as u64;
    }
    Ok(())
}
