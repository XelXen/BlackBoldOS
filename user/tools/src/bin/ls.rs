//! ls [-al] [files...]: what is in a directory
//!
//!   -a   also the hidden files, their names start with a dot
//!   -l   one per line, with size and date

#![no_std]
#![no_main]

use rt::*;

rt::main!(main);

struct Item {
    name: String,
    stat: Stat,
}

fn main() -> Result<(), String> {
    let options = options("al")?;
    let names = if options.rest.is_empty() { vec!["."] } else { options.rest.clone() };
    let (mut files, mut dirs) = (Vec::new(), Vec::new());
    for name in &names {
        match fs::stat(name) {
            Ok(stat) if stat.kind == kind::DIR => dirs.push(*name),
            Ok(stat) => files.push(Item { name: name.to_string(), stat }),
            Err(e) => complain(format!("{name}: {e}")),
        }
    }
    let mut empty = files.is_empty();
    show(files, options.has('l'));
    for dir in dirs {
        if !empty {
            println!();
        }
        empty = false;
        if names.len() > 1 {
            println!("{dir}:");
        }
        let entries = match fs::list(dir) {
            Ok(entries) => entries,
            Err(e) => {
                complain(format!("{dir}: {e}"));
                continue;
            }
        };
        let seen = entries.into_iter().filter(|e| options.has('a') || !e.name.starts_with('.'));
        let item = |e: fs::Entry| {
            let kind = Stat { kind: e.kind, ..Stat::default() };
            let stat =
                if options.has('l') { fs::stat(&fs::join(dir, &e.name)).unwrap_or(kind) } else { kind };
            Item { name: e.name, stat }
        };
        show(seen.map(item).collect(), options.has('l'));
    }
    Ok(())
}

fn show(items: Vec<Item>, long: bool) {
    let terminal = fs::File { fd: 1 }.is_terminal();
    let name = |item: &Item| {
        let (color, sign) = match item.stat.kind {
            kind::DIR => ("\x1b[1;34m", "/"),
            kind::DEVICE => ("\x1b[33m", ""),
            _ if item.name.ends_with(".crisp") => ("\x1b[32m", ""),
            _ => ("", ""),
        };
        match terminal && !color.is_empty() {
            true => format!("{color}{}\x1b[m{sign}", item.name),
            false => format!("{}{sign}", item.name),
        }
    };
    if long {
        for item in &items {
            println!("{:>10}  {}  {}", item.stat.size, time::Date::new(item.stat.modified), name(item));
        }
        return;
    }
    if !terminal {
        items.iter().for_each(|item| println!("{}", name(item)));
        return;
    }
    // in columns, sorted from top to bottom
    let len = |item: &Item| item.name.chars().count() + (item.stat.kind == kind::DIR) as usize;
    let width = items.iter().map(len).max().unwrap_or(0) + 2;
    let columns = (terminal::size().0 / width).max(1);
    let rows = items.len().div_ceil(columns);
    for y in 0..rows {
        let mut gap = 0;
        for item in items.iter().skip(y).step_by(rows) {
            print!("{:gap$}{}", "", name(item));
            gap = width - len(item);
        }
        println!();
    }
}
