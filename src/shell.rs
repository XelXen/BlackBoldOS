// tiny shell inside the kernel, for when there is no disk with a real one

use crate::{acpi, cpu, disk, mem, screen, time, tty, VERSION};
use alloc::string::String;
use alloc::vec::Vec;

pub fn run() -> ! {
    println!("type 'help' for commands");
    loop {
        print!("> ");
        let Some(line) = read_line() else {
            println!();
            continue;
        };
        let line = line.trim();
        let (cmd, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
        match cmd {
            "help" => {
                println!(
                    "commands: help, echo, about, version, mem, clear, halt, reboot, uptime, screen, log, disk, ls, cat"
                )
            }
            "echo" => println!("{}", rest.trim_start()),
            "about" => println!("BlackBoldOS - minimal freestanding OS, this is its rescue shell"),
            "version" => println!("BlackBoldOS v{VERSION}"),
            "mem" => print!("{}", mem::report()),
            "clear" => print!("\x1b[2J\x1b[H"),
            "uptime" => println!("{} s", time::now() / 1_000_000_000),
            "screen" => print!("{}", screen::describe()),
            "disk" => print!("{}", disk::describe()),
            "ls" => list(&boldfs::normalize("/", rest)),
            "cat" => cat(&boldfs::normalize("/", rest)),
            "log" => print!("{}", crate::log::text()),
            "panic" => panic!("you asked for it"),
            "halt" => halt(),
            "reboot" => {
                println!("rebooting...");
                disk::close();
                acpi::reboot();
            }
            "" => {}
            _ => println!("unknown command: {cmd}"),
        }
    }
}

fn list(path: &str) {
    let entries = disk::with(|fs| {
        let entries = fs.read_dir(path)?;
        entries.into_iter().map(|e| Ok((fs.stat(e.ino)?.size, e))).collect::<Result<Vec<_>, _>>()
    });
    match entries {
        Err(e) => println!("ls: {path}: {e}"),
        Ok(entries) => {
            for (size, e) in entries {
                println!("{size:10} {}{}", e.name, if e.kind == boldfs::Kind::Dir { "/" } else { "" });
            }
        }
    }
}

fn cat(path: &str) {
    let mut at = 0;
    loop {
        let mut buf = alloc::vec![0u8; 4096];
        match disk::with(|fs| fs.lookup(path).and_then(|ino| fs.read(ino, at, &mut buf))) {
            Ok(0) => return,
            Ok(n) => tty::write(&buf[..n]),
            Err(e) => return println!("cat: {path}: {e}"),
        }
        at += buf.len() as u64;
    }
}

/// None after ctrl-c
fn read_line() -> Option<String> {
    let mut line = Vec::new();
    let mut buf = [0u8; 128];
    loop {
        let len = tty::read(&mut buf).ok()?;
        line.extend_from_slice(&buf[..len]);
        if len == 0 || line.ends_with(b"\n") {
            return Some(String::from_utf8_lossy(&line).into_owned());
        }
    }
}

pub fn halt() -> ! {
    println!("halting...");
    disk::close();
    acpi::power_off();
    println!("this machine doesn't switch itself off, you can do it now");
    cpu::stop()
}
