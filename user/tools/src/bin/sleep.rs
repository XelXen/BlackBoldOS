//! sleep seconds: does nothing for a while, 0.5 works too

#![no_std]
#![no_main]

use rt::*;

rt::main!(main);

fn main() -> Result<(), String> {
    let args = args();
    let text = args.get(1).ok_or("how many seconds?")?;
    let (whole, part) = text.split_once('.').unwrap_or((text, "0"));
    let whole: u64 = whole.parse().map_err(|_| format!("'{text}' is not a number"))?;
    let part: u64 = format!("{part:0<3.3}").parse().map_err(|_| format!("'{text}' is not a number"))?;
    time::sleep(whole.saturating_mul(1000).saturating_add(part)).map_err(|e| e.to_string())
}
