//! touch files...: makes empty files, or sets the date of the ones that exist to now

#![no_std]
#![no_main]

use rt::*;

rt::main!(main);

fn main() -> Result<(), String> {
    let options = options("")?;
    if options.rest.is_empty() {
        return Err("which file?".into());
    }
    for name in &options.rest {
        touch(name).about(name).unwrap_or_else(complain);
    }
    Ok(())
}

fn touch(name: &str) -> Result<(), Error> {
    let file = fs::File::with(name, open::WRITE | open::CREATE)?;
    sys::truncate(file.fd, file.stat()?.size)
}
