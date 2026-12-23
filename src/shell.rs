// tiny shell inside the kernel, for when there is no disk with a real one

use crate::{acpi, cpu, mem, screen, time, tty, VERSION};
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
                    "commands: help, echo, about, version, mem, clear, halt, reboot, uptime, screen, log"
                )
            }
            "echo" => println!("{}", rest.trim_start()),
            "about" => println!("BlackBoldOS - minimal freestanding OS, this is its rescue shell"),
            "version" => println!("BlackBoldOS v{VERSION}"),
            "mem" => print!("{}", mem::report()),
            "clear" => print!("\x1b[2J\x1b[H"),
            "uptime" => println!("{} s", time::now() / 1_000_000_000),
            "screen" => print!("{}", screen::describe()),
            "log" => print!("{}", crate::log::text()),
            "panic" => panic!("you asked for it"),
            "halt" => halt(),
            "reboot" => {
                println!("rebooting...");
                acpi::reboot();
            }
            "" => {}
            _ => println!("unknown command: {cmd}"),
        }
    }
}

/// None after ctrl-c
fn read_line() -> Option<String> {
    let mut line = Vec::new();
    let mut buf = [0u8; 128];
    loop {
        let len = tty::read(&mut buf)?;
        line.extend_from_slice(&buf[..len]);
        if len == 0 || line.ends_with(b"\n") {
            return Some(String::from_utf8_lossy(&line).into_owned());
        }
    }
}

pub fn halt() -> ! {
    println!("halting...");
    acpi::power_off();
    println!("this machine doesn't switch itself off, you can do it now");
    cpu::stop()
}
