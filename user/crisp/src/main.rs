//! crisp [file] [words]: run a crisp program, or type one in line by line
//!
//!   crisp               try things out, :quit or ctrl-d leaves
//!   crisp hello.crisp   run a file. just hello.crisp does the same
//!
//! The language in short:
//!   let x = 5;  x = x + 1;            numbers, "text", true, false, nil, [1, 2]
//!   fn add(a, b) { return a + b; }    fn(a) { a * 2 } is one without a name
//!   if x > 5 { ... } else { ... }     while x > 0 { ... break; continue; }
//!   + - * / %  == != < > <= >=  && || !   list[0] = "first";   // comment
//!
//! What is always there:
//!   print(...)  input("name? ")  type(x)  str(x)  num("4.2")  len(x)
//!   push(list, x)  pop(list)  slice(x, from, to)  code("a")  char(97)
//!   abs floor sqrt min max rand  clock()  sleep(seconds)
//!   read(file)  write(file, x)  args()  exit(status)
//!
//! In between, :env shows all variables. https://github.com/XelXen/crisp

#![no_std]
#![no_main]

use crisp::ast::Globals;
use crisp::lexer::{Kind, Lexer, KEYWORDS};
use crisp::{builtins, parse, Interp, Stop, Value, World, VERSION};
use rt::io::Lines;
use rt::line::{Completion, End};
use rt::terminal::{read_line, Keys};
use rt::*;

rt::main!(main);

const HISTORY: &str = "/home/.crisp_history";

fn main() -> Result<i32, String> {
    let mut words = args();
    words.remove(0);
    // the editor wants to know where a program failed. what is on the screen it can't see
    let report = match words[..] {
        ["--report", report, ..] => {
            words.drain(..2);
            Some(report)
        }
        _ => None,
    };
    let file = match words.first() {
        Some(&"--version" | &"-v") => {
            println!("crisp {VERSION}");
            return Ok(0);
        }
        Some(file) => file,
        None if (fs::File { fd: 0 }).is_terminal() => return Ok(session()),
        None => "-",
    };
    let source = fs::File::input(file).and_then(|f| f.read_all()).about(file)?;
    words.drain(..1.min(words.len()));
    Ok(run(&source, words, report))
}

struct Os {
    lines: Lines,
    /// what comes after the file
    args: Vec<&'static str>,
}

impl World for Os {
    fn print(&mut self, text: &[u8]) {
        io::write(text);
    }

    fn input(&mut self) -> Option<Vec<u8>> {
        self.lines.next_bytes().ok().flatten()
    }

    fn read(&mut self, path: &str) -> Option<Vec<u8>> {
        fs::read(path).ok()
    }

    fn write(&mut self, path: &str, data: &[u8]) -> bool {
        fs::write(path, data).is_ok()
    }

    fn args(&mut self) -> Vec<Vec<u8>> {
        self.args.iter().map(|a| (*a).into()).collect()
    }

    fn clock(&mut self) -> i64 {
        time::now() as i64
    }

    fn sleep(&mut self, ms: u64) {
        io::flush();
        let _ = time::sleep(ms); // ctrl-c ends it early
    }

    fn random(&mut self) -> u64 {
        random()
    }

    fn interrupted(&mut self) -> bool {
        process::interrupted()
    }
}

fn interp(args: Vec<&'static str>) -> Interp {
    Interp::new(Box::new(Os { lines: Lines::stdin(), args }))
}

/// a whole program, gives its exit status
fn run(source: &[u8], args: Vec<&'static str>, report: Option<&str>) -> i32 {
    let program = match parse(source, &mut Globals::default()) {
        Ok(program) => program,
        Err(e) => {
            println!("parse error: {e}");
            return 1;
        }
    };
    let mut interp = interp(args);
    let status = match interp.run(&program) {
        Err(Stop::Error(e)) => {
            println!("{e}");
            if let Some(report) = report {
                let _ = fs::write(report, format!("{}\n{}", e.line, e.message).as_bytes());
            }
            1
        }
        Err(Stop::Exit(status)) => status,
        _ => 0,
    };
    // the kernel is faster at cleaning up
    core::mem::forget(interp);
    status
}

/// line by line, everything stays until the end
fn session() -> i32 {
    process::catch_interrupt();
    println!("crisp {VERSION} - type :quit to exit");
    let mut history: Vec<String> =
        fs::read_text(HISTORY).unwrap_or_default().lines().map(String::from).collect();
    let mut keys = Keys::one_by_one(0);
    let mut interp = interp(Vec::new());
    let mut globals = Globals::default();
    let mut source = String::new();
    loop {
        let prompt = if source.is_empty() { ">> " } else { ".. " };
        let line = match read_line(&mut keys, prompt, &history, |text| complete(text, &globals)) {
            Ok(End::Line(line)) => line,
            Ok(End::Interrupted) => {
                source.clear();
                continue;
            }
            Ok(End::Eof) | Err(_) => return 0,
        };
        match line.trim() {
            ":quit" => return 0,
            ":env" if source.is_empty() => {
                show_variables(&globals, &interp);
                continue;
            }
            "" if source.is_empty() => continue,
            text => {
                if !text.is_empty() && history.last() != Some(&line) {
                    remember(&line);
                    history.push(line.clone());
                }
            }
        }
        source.push_str(&line);
        source.push('\n');
        if open_brackets(&source) > 0 {
            continue;
        }
        match parse(core::mem::take(&mut source).as_bytes(), &mut globals) {
            Err(e) => println!("oops: {e}"),
            Ok(program) => match interp.run(&program) {
                Ok(Value::Nil) => {}
                Ok(value) => {
                    io::write(&value.show());
                    println!();
                }
                Err(Stop::Error(e)) => println!("{e}"),
                Err(Stop::Exit(status)) => return status,
                Err(_) => {}
            },
        }
        process::interrupted(); // it was meant for what just ran
    }
}

/// how many ( [ { are still waiting to be closed
fn open_brackets(source: &str) -> i32 {
    let mut lexer = Lexer::new(source.as_bytes());
    let mut open = 0;
    loop {
        match lexer.next_token().kind {
            Kind::LeftParen | Kind::LeftBracket | Kind::LeftBrace => open += 1,
            Kind::RightParen | Kind::RightBracket | Kind::RightBrace => open -= 1,
            Kind::Eof => return open,
            _ => {}
        }
    }
}

fn show_variables(globals: &Globals, interp: &Interp) {
    let slots = interp.globals.slots.borrow();
    let mut all: Vec<_> = globals
        .names
        .iter()
        .zip(slots.iter())
        .filter_map(|(name, slot)| Some((name, slot.as_ref()?)))
        .collect();
    all.sort_by_key(|(name, _)| *name);
    for (name, value) in all {
        print!("{name} = ");
        io::write(&value.show());
        println!();
    }
}

fn remember(line: &str) {
    let done = fs::File::append(HISTORY).and_then(|f| f.write_all(format!("{line}\n").as_bytes()));
    let _ = done; // not worth a complaint
}

/// names that start with the word before the cursor
fn complete(text: &str, globals: &Globals) -> Completion {
    let word = text.rsplit(|c: char| !c.is_alphanumeric() && c != '_').next().unwrap_or("");
    if word.is_empty() {
        return Completion::default();
    }
    let mut options: Vec<(String, String)> = Vec::new();
    let functions = builtins::BUILTINS.iter().map(|b| (format!("{}(", b.name), b.name.into()));
    let keywords = KEYWORDS.iter().map(|(word, _)| (word.to_string(), word.to_string()));
    let names = globals.names.iter().map(|name| (name.to_string(), name.to_string()));
    for option in functions.chain(keywords).chain(names) {
        if option.1.starts_with(word) && options.iter().all(|o| o.1 != option.1) {
            options.push(option);
        }
    }
    options.sort();
    Completion { start: text.chars().count() - word.chars().count(), options }
}
