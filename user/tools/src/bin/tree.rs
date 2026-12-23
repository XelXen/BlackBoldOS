//! tree [dir]: a directory and everything below it, as a tree

#![no_std]
#![no_main]

use rt::*;

rt::main!(main);

fn main() -> Result<(), String> {
    let args = args();
    let dir = args.get(1).unwrap_or(&".");
    println!("{dir}");
    let mut count = (0, 0);
    show(dir, "", &mut count)?;
    println!("{} directories, {} files", count.0, count.1);
    Ok(())
}

fn show(dir: &str, before: &str, count: &mut (usize, usize)) -> Result<(), String> {
    let mut entries = fs::list(dir).about(dir)?;
    entries.retain(|e| !e.name.starts_with('.'));
    for (i, entry) in entries.iter().enumerate() {
        let last = i + 1 == entries.len();
        println!("{before}{} {}", if last { "└──" } else { "├──" }, entry.name);
        if entry.kind == kind::DIR {
            count.0 += 1;
            let before = format!("{before}{}", if last { "    " } else { "│   " });
            show(&fs::join(dir, &entry.name), &before, count)?;
        } else {
            count.1 += 1;
        }
    }
    Ok(())
}
