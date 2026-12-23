//! time command [args...]: how long a command takes

#![no_std]
#![no_main]

use rt::*;

rt::main!(main);

fn main() -> Result<i32, String> {
    let args = args();
    let command = args.get(1).ok_or("which command?")?;
    let (path, first) = process::find(command).ok_or(format!("{command}: no such command"))?;
    let all: Vec<&str> = first.iter().map(|a| a.as_str()).chain(args[2..].iter().copied()).collect();
    let start = time::uptime();
    let status = process::run(&path, &all).about(command)?;
    let took = time::uptime() - start;
    eprintln!("{}.{:03} s", took / 1_000_000_000, took / 1_000_000 % 1000);
    Ok(status)
}
