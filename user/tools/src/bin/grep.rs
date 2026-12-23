//! grep [-inclvr] pattern [files...]: lines that have something in them
//!
//!   -i   upper and lower case are the same
//!   -n   with line numbers
//!   -c   only count them
//!   -l   only the names of the files
//!   -v   the lines that don't have it
//!   -r   directories too, with everything in them
//!
//! In the pattern . is any letter, [a-z] one of these, ^ and $ the start and the end
//! of the line, and *, + or ? say how often the thing before may be there. \d \w \s
//! are digits, letters and spaces, and \. is just a dot.

#![no_std]
#![no_main]

use rt::pattern::Pattern;
use rt::*;

rt::main!(main);

struct Search {
    pattern: Pattern,
    options: Options,
    names: bool,
    color: bool,
    found: bool,
}

fn main() -> Result<i32, String> {
    let mut options = options("inclvr")?;
    if options.rest.is_empty() {
        return Err("what should I look for?".into());
    }
    let pattern = Pattern::new(options.rest.remove(0), options.has('i'))?;
    let names = options.rest.len() > 1 || options.has('r');
    let color = fs::File { fd: 1 }.is_terminal();
    let files = if options.has('r') && options.rest.is_empty() { vec!["."] } else { options.inputs() };
    let mut search = Search { pattern, options, names, color, found: false };
    for name in files {
        if search.options.has('r') && name != "-" {
            let mut all = Vec::new();
            fs::walk(name, 0, &mut |path, _, stat| {
                if stat.kind == kind::FILE {
                    all.push(path.to_string());
                }
            })
            .unwrap_or_else(complain);
            all.iter().for_each(|path| search.file(path).unwrap_or_else(complain));
        } else {
            search.file(name).unwrap_or_else(complain);
        }
    }
    Ok(!search.found as i32)
}

impl Search {
    fn file(&mut self, name: &str) -> Result<(), String> {
        let mut lines = io::Lines::new(fs::File::input(name).about(name)?);
        let mut number = 0;
        let mut count = 0;
        while let Some(line) = lines.next_line().about(name)? {
            number += 1;
            let letters: Vec<char> = line.chars().collect();
            if self.pattern.find(&letters, 0).is_some() == self.options.has('v') {
                continue;
            }
            self.found = true;
            if self.options.has('l') {
                println!("{name}");
                return Ok(());
            }
            count += 1;
            if self.options.has('c') {
                continue;
            }
            if self.names {
                print!("{name}:");
            }
            if self.options.has('n') {
                print!("{number}:");
            }
            if self.color && !self.options.has('v') {
                self.show(&letters);
            } else {
                println!("{line}");
            }
        }
        if self.options.has('c') && !self.options.has('l') {
            if self.names {
                print!("{name}:");
            }
            println!("{count}");
        }
        Ok(())
    }

    /// what fits is red
    fn show(&self, line: &[char]) {
        let mut out = String::new();
        let mut at = 0;
        while let Some((start, end)) = self.pattern.find(line, at).filter(|(a, b)| b > a) {
            out.extend(&line[at..start]);
            out.push_str("\x1b[1;31m");
            out.extend(&line[start..end]);
            out.push_str("\x1b[m");
            at = end;
        }
        out.extend(&line[at..]);
        println!("{out}");
    }
}
