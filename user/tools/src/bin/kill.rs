//! kill pid...: ends programs, ps shows their numbers

#![no_std]
#![no_main]

use rt::*;

rt::main!(main);

fn main() -> Result<(), String> {
    let pids = &args()[1..];
    if pids.is_empty() {
        return Err("which one? ps shows the numbers".into());
    }
    for pid in pids {
        let number = pid.parse().map_err(|_| format!("'{pid}' is not a number"))?;
        process::kill(number).about(pid).unwrap_or_else(complain);
    }
    Ok(())
}
