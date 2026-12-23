//! edit [+line] [files]: write texts and programs
//!
//!   edit notes.txt          makes the file if there is none
//!   edit +12 hello.crisp    starts in line 12
//!   ls | edit               takes any text
//!
//! ctrl-s        save                  alt-s         save under another name
//! ctrl-o        open a file           ctrl-n        an empty one
//! F6            next open file        ctrl-w        close it
//! F5            save and run it       ctrl-q        quit
//!
//! ctrl-z        undo                  ctrl-y        redo
//! ctrl-c        copy                  ctrl-x        cut
//! ctrl-v        paste                 ctrl-a        select everything
//! ctrl-d        duplicate             ctrl-k        delete the line
//! alt-up/down   move the line         tab           indent, shift-tab goes back
//! ctrl-/        comment, and back     ctrl-space    complete the word
//!
//! ctrl-f        find                  enter, down   next one, up: the one before
//! ctrl-r        replace               F3            next one, later
//! ctrl-g        go to a line          ctrl-home/end start and end of the text
//!
//! ctrl with left and right goes from word to word, and shift with any of these
//! selects. Without a selection copy, cut and duplicate are about the whole line.
//!
//! In a crisp file the editor shows the line of a mistake when you save or run it.

#![no_std]
#![no_main]

use edit::{Editor, Files, Wish};
use rt::keys::Code;
use rt::process::Group;
use rt::screen::Screen;
use rt::terminal::{size, Keys, Raw};
use rt::*;

rt::main!(main);

/// how crisp tells us where a program failed
const REPORT: &str = "/home/.edit-report";
/// every letter takes a few bytes of memory
const TOO_BIG: u64 = 16 << 20;

struct System;

/// ~ is where all your files are
fn from_home(path: &str) -> String {
    match path.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => format!("/home{rest}"),
        _ => path.into(),
    }
}

impl Files for System {
    fn read(&mut self, path: &str) -> Result<Option<Vec<u8>>, String> {
        match fs::stat(path) {
            Ok(stat) if stat.size > TOO_BIG => return Err("is too big to edit".into()),
            Err(Error::NotFound) => {
                let dir = &path[..path.rfind('/').unwrap_or(0)];
                let there = dir.is_empty() || fs::is_dir(dir);
                return if there { Ok(None) } else { Err(format!("there is no {dir}")) };
            }
            _ => {}
        }
        fs::read(path).map(Some).map_err(|e| e.to_string())
    }

    fn write(&mut self, path: &str, data: &[u8]) -> Result<(), String> {
        let result = match fs::stat(path) {
            // a new file would only be one of them
            Ok(stat) if stat.links > 1 => fs::write(path, data).and_then(|_| sys::sync()),
            _ => fs::replace(path, data),
        };
        result.map_err(|e| e.to_string())
    }

    fn stamp(&mut self, path: &str) -> Option<(u64, u64)> {
        fs::stat(path).ok().map(|stat| (stat.modified, stat.size))
    }

    fn full_path(&mut self, path: &str) -> String {
        fs::full_path(&from_home(path))
    }

    fn complete(&mut self, start: &str) -> Vec<String> {
        let start = from_home(start);
        let (dir, name) = start.split_at(start.rfind('/').map_or(0, |slash| slash + 1));
        let fits =
            |e: &&fs::Entry| e.name.starts_with(name) && (e.name.starts_with('.') <= name.starts_with('.'));
        let list = fs::list(if dir.is_empty() { "." } else { dir }).unwrap_or_default();
        let paths = list.iter().filter(fits).map(|e| {
            let end = if e.kind == kind::DIR { "/" } else { "" };
            format!("{dir}{}{end}", e.name)
        });
        paths.collect()
    }
}

fn main() -> Result<(), String> {
    if !(fs::File { fd: 1 }).is_terminal() {
        return Err("this needs the screen".into());
    }
    let mut editor = {
        let (columns, rows) = size();
        Editor::new(columns, rows)
    };
    // the text may come through a pipe, the keys never do
    let terminal = fs::File::open("/dev/tty").about("/dev/tty")?;
    let input = fs::File { fd: 0 };
    if !input.is_terminal() {
        editor.show(input.read_all().about("input")?);
    }
    let mut line = None;
    for word in &args()[1..] {
        match word.strip_prefix('+').and_then(|n| n.parse().ok()) {
            Some(n) => line = Some(n),
            None => editor.open(word, &mut System),
        }
        if let Some((message, true)) = &editor.message {
            return Err(message.clone());
        }
    }
    editor.current = 0;
    if let Some(line) = line {
        editor.go_to(line, 1);
    }

    // ctrl-c is a key like all others here, but not while a program runs
    process::catch_interrupt();
    let mut raw = Raw::new();
    enter();
    let mut screen = Screen::new(editor.columns, editor.rows);
    let mut keys = Keys::new(terminal.fd);
    let mut out = String::new();
    loop {
        // many keys at once are only shown once
        if !keys.waiting() {
            let cursor = editor.draw(&mut screen);
            screen.show(cursor, &mut out);
            io::write(out.as_bytes());
            io::flush();
            out.clear();
        }
        let Ok(key) = keys.next_key() else { break };
        match editor.key(key, &mut System) {
            Wish::Nothing => {}
            Wish::Quit => break,
            Wish::Redraw => screen = Screen::new(editor.columns, editor.rows),
            Wish::Run(path) => {
                leave();
                drop(raw);
                let mistake = run(&path, terminal.fd);
                raw = Raw::new();
                print!("\n\x1b[90mpress any key to go back\x1b[m");
                io::flush();
                while keys.next_key().is_ok_and(|key| matches!(key.code, Code::Size(..))) {}
                println!();
                enter();
                (editor.columns, editor.rows) = size();
                screen = Screen::new(editor.columns, editor.rows);
                editor.ran(mistake);
            }
        }
    }
    leave();
    drop(raw);
    Ok(())
}

/// to the second screen, and pasted text should say that it is
fn enter() {
    print!("\x1b[?1049h\x1b[?2004h");
}

fn leave() {
    print!("\x1b[?2004l\x1b[?25h\x1b[m\x1b[?1049l");
    io::flush();
}

/// gives the line where it failed, if it did
fn run(path: &str, terminal: u32) -> Option<(usize, String)> {
    let (program, mut args) = process::find(path)?;
    if program == "/bin/crisp" {
        args.splice(1..1, ["--report".into(), REPORT.into()]);
    }
    let args: Vec<&str> = args.iter().map(|a| &a[..]).collect();
    let me = process::front();
    let result = process::spawn(&program, &args, [terminal, 1, 2], Group::New, true).and_then(process::wait);
    process::set_front(me);
    match result {
        Err(e) => eprintln!("{program}: {e}"),
        Ok(status) => {
            if let Some(reason) = status::describe(status) {
                println!("{reason}");
            }
        }
    }
    let report = fs::read_text(REPORT).ok()?;
    let _ = fs::remove(REPORT);
    let (line, message) = report.split_once('\n')?;
    Some((line.parse().ok()?, message.into()))
}
