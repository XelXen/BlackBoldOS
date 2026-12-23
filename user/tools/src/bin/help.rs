//! help [command]: all commands, or how to use one of them

#![no_std]
#![no_main]

use rt::*;

rt::main!(main);

const DIR: &str = "/share/help";

fn main() -> Result<(), String> {
    if let Some(name) = args().get(1) {
        let text = fs::read_text(&fs::join(DIR, name)).map_err(|_| format!("there is no help for {name}"))?;
        print!("{text}");
        return Ok(());
    }
    let mut rows = Vec::new();
    for entry in fs::list(DIR).about(DIR)? {
        let text = fs::read_text(&fs::join(DIR, &entry.name)).unwrap_or_default();
        let what = text.lines().next().and_then(|l| l.split_once(": ")).map_or("", |(_, what)| what);
        rows.push((entry.name, what.to_string()));
    }
    let width = rows.iter().map(|(name, _)| name.len()).max().unwrap_or(0);
    for (name, what) in rows {
        println!("  \x1b[1m{name:width$}\x1b[m  {what}");
    }
    println!("\n'help sh' tells what the shell can do, 'help edit' is about the editor");
    Ok(())
}
