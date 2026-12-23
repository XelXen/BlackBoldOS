//! mkdir [-p] dirs...: makes directories
//!
//!   -p   also the ones above it. no error if it is there already

#![no_std]
#![no_main]

use rt::*;

rt::main!(main);

fn main() -> Result<(), String> {
    let options = options("p")?;
    if options.rest.is_empty() {
        return Err("how should it be called?".into());
    }
    for name in &options.rest {
        if options.has('p') {
            for (end, _) in name.match_indices('/').filter(|(i, _)| *i > 0) {
                if !fs::is_dir(&name[..end]) {
                    fs::make_dir(&name[..end]).about(&name[..end])?;
                }
            }
            if fs::is_dir(name) {
                continue;
            }
        }
        fs::make_dir(name).about(name).unwrap_or_else(complain);
    }
    Ok(())
}
