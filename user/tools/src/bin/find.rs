//! find [dir] [name]: all files in a directory and below
//!
//! With a name only the ones that are called so. It may have wildcards, but put
//! quotes around it or the shell already fills it in: find / '*.crisp'

#![no_std]
#![no_main]

use rt::*;

rt::main!(main);

fn main() -> Result<(), String> {
    let options = options("")?;
    let (dir, name) = match options.rest[..] {
        [] => (".", "*"),
        [dir] if fs::is_dir(dir) => (dir, "*"),
        [name] => (".", name),
        [dir, name] => (dir, name),
        _ => return Err("one directory and one name at most".into()),
    };
    let mut found = false;
    fs::walk(dir, 0, &mut |path, _, _| {
        if glob::matches(name, fs::file_name(path)) {
            println!("{path}");
            found = true;
        }
    })?;
    if found {
        Ok(())
    } else {
        Err(format!("there is no {name}"))
    }
}
