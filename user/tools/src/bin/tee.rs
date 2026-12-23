//! tee [-a] files...: writes what comes through the pipe into files, and passes it on
//!
//!   -a   to the end of the files

#![no_std]
#![no_main]

use rt::*;

rt::main!(main);

fn main() -> Result<(), String> {
    let options = options("a")?;
    let open = if options.has('a') { fs::File::append } else { fs::File::create };
    let mut files = Vec::new();
    for name in &options.rest {
        files.push((name, open(name).about(name)?));
    }
    let mut buf = vec![0; 64 * 1024];
    loop {
        let len = fs::File { fd: 0 }.read(&mut buf).map_err(|e| e.to_string())?;
        if len == 0 {
            return Ok(());
        }
        for (name, file) in &files {
            file.write_all(&buf[..len]).about(name)?;
        }
        io::write(&buf[..len]);
    }
}
