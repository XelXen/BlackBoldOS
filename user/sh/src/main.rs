//! sh [script [args...]]: the shell
//!
//! Starts programs, by their name in /bin or by the path of a file. Files that end
//! with .crisp or .sh are started with crisp and sh.
//!
//!   a; b        first a, then b
//!   a && b      b only if a went well, with || only if it didn't
//!   a | b       b reads what a writes
//!   a &         don't wait for a
//!   a > file    write into a file. >> adds to its end, < reads from it, 2> is for errors
//!   *.txt       all files that end with .txt. there are also ? and [a-z], ~ is /home
//!   'a b' "a b" a\ b   one word with a space in it
//!   $?          how the last command went, 0 is good. $1 $2 ... are the arguments of a script
//!
//! Commands of its own: cd [dir], exit [status], wait (for everything started with &).
//!
//! Keys: tab completes names, up and down go through what was typed before (only what
//! starts the same way), ctrl-c stops a program, ctrl-\ even one that doesn't want to.
//! ctrl-a and ctrl-e go to the start and the end, ctrl-w ctrl-u and ctrl-k cut, ctrl-y
//! puts it back.

#![no_std]
#![no_main]

extern crate alloc;

use rt::process::Group;
use rt::terminal::Keys;
use rt::{format, print, println, vec, Error, String, ToString, Vec};
use rt::{fs, glob, io, process, status, sys, terminal};
use sh::{Command, Redirect, Step, To, When, Word};

rt::main!(main);

const HISTORY: &str = "/home/.history";
const BUILTIN: [&str; 3] = ["cd", "exit", "wait"];

struct Shell {
    /// of the last command
    status: i32,
    /// of the script, the first one is its name
    args: Vec<&'static str>,
    /// a person is typing
    interactive: bool,
    /// (pid, name) of what was started with &
    background: Vec<(u32, String)>,
}

fn main() -> i32 {
    let args = rt::args();
    let mut shell = Shell { status: 0, args: args[1..].to_vec(), interactive: false, background: vec![] };
    if let ["-c", line] = args[1..] {
        shell.line(line);
        return shell.status;
    }
    let mut lines = match args.get(1) {
        Some(script) => match fs::File::open(script) {
            Ok(file) => io::Lines::new(file),
            Err(e) => {
                rt::eprintln!("sh: {script}: {e}");
                return 1;
            }
        },
        None if (fs::File { fd: 0 }).is_terminal() => shell.talk(),
        None => io::Lines::stdin(),
    };
    while let Some(line) = io::check(lines.next_line()) {
        shell.line(&line);
    }
    shell.status & 0xFF
}

impl Shell {
    fn talk(&mut self) -> ! {
        self.interactive = true;
        process::catch_interrupt();
        let mut history: Vec<String> =
            fs::read_text(HISTORY).unwrap_or_default().lines().map(|l| l.to_string()).collect();
        if history.len() > 2000 {
            history.drain(..history.len() - 1000);
            let _ = fs::write(HISTORY, (history.join("\n") + "\n").as_bytes());
        }
        println!("type 'help' for commands");
        let mut keys = Keys::one_by_one(0);
        loop {
            self.look_after_background();
            let color = if self.status == 0 { 32 } else { 31 };
            let prompt = format!("\x1b[1m{}\x1b[{color}m> \x1b[0m", fs::current_dir());
            let line = match terminal::read_line(&mut keys, &prompt, &history, complete) {
                Ok(rt::line::End::Line(line)) => line,
                Ok(rt::line::End::Eof) => process::exit(0),
                Ok(rt::line::End::Interrupted) => {
                    self.status = 0;
                    continue;
                }
                Err(Error::Interrupted) => {
                    process::interrupted();
                    println!();
                    continue;
                }
                Err(_) => {
                    // somebody else has the terminal, take it back
                    process::set_front(process::id());
                    continue;
                }
            };
            if !line.trim().is_empty() && history.last() != Some(&line) {
                if let Ok(file) = fs::File::append(HISTORY) {
                    let _ = file.write_all(format!("{line}\n").as_bytes());
                }
                history.push(line.clone());
            }
            self.line(&line);
        }
    }

    fn line(&mut self, line: &str) {
        let steps = match sh::parse(line) {
            Ok(steps) => steps,
            Err(e) => return self.fail(&e),
        };
        for step in &steps {
            let wanted = match step.when {
                When::Always => true,
                When::Success => self.status == 0,
                When::Failure => self.status != 0,
            };
            if wanted {
                self.step(step);
            }
            if self.status == status::INTERRUPTED {
                break;
            }
        }
    }

    fn fail(&mut self, what: &str) {
        rt::eprintln!("sh: {what}");
        self.status = 1;
    }

    fn step(&mut self, step: &Step) {
        let mut commands = Vec::new();
        for command in &step.commands {
            match self.words(command) {
                Ok(words) => commands.push(words),
                Err(e) => return self.fail(&e),
            }
        }
        if let Some(name) = commands.iter().find_map(|c| c.first()).filter(|n| BUILTIN.contains(&n.as_str()))
        {
            if commands.len() > 1 || step.background || !step.commands[0].redirects.is_empty() {
                return self.fail(&format!("{name} only works on its own"));
            }
            return self.builtin(&commands[0]);
        }
        // find all of them first, so that we don't start only a half
        let mut programs = Vec::new();
        for words in &commands {
            match words.first().map(|name| process::find(name).ok_or(name)) {
                Some(Err(name)) => return self.fail(&format!("{name}: no such command, 'help' lists them")),
                found => programs.push(found.and_then(Result::ok)),
            }
        }
        match self.start(step, &commands, &programs) {
            Ok(pids) if step.background => {
                if let Some(pid) = pids.last() {
                    self.status = 0;
                    println!("[{pid}]");
                    self.background.extend(pids.iter().map(|pid| (*pid, commands[0].join(" "))));
                }
            }
            Ok(pids) => self.wait_for(&pids),
            Err((pids, e)) => {
                pids.iter().for_each(|pid| _ = process::kill(*pid));
                self.wait_for(&pids);
                self.fail(&e);
            }
        }
    }

    /// everything filled in: $1, wildcards and so on
    fn words(&self, command: &Command) -> Result<Vec<String>, String> {
        let mut out = Vec::new();
        for word in &command.words {
            let pattern = self.pattern(word);
            if !glob::special(&pattern) {
                out.push(glob::unescape(&pattern));
                continue;
            }
            let found = glob::files(&pattern);
            if found.is_empty() {
                return Err(format!("no file fits {pattern}"));
            }
            out.extend(found);
        }
        Ok(out)
    }

    fn pattern(&self, word: &Word) -> String {
        sh::pattern(word, &|name| match name.to_digit(10) {
            Some(i) => self.args.get(i as usize).unwrap_or(&"").to_string(),
            None => self.status.to_string(),
        })
    }

    fn redirect(&self, r: &Redirect) -> Result<fs::File, String> {
        let name = glob::unescape(&self.pattern(&r.file));
        let file = match r.to {
            To::Read => fs::File::open(&name),
            To::Write => fs::File::create(&name),
            _ => fs::File::append(&name),
        };
        file.map_err(|e| format!("{name}: {e}"))
    }

    /// start all commands of a pipeline. if that fails, some may run already
    #[allow(clippy::type_complexity)]
    fn start(
        &self,
        step: &Step,
        commands: &[Vec<String>],
        programs: &[Option<(String, Vec<String>)>],
    ) -> Result<Vec<u32>, (Vec<u32>, String)> {
        let mut pids: Vec<u32> = Vec::new();
        // where the next command reads
        let mut input: Option<fs::File> = None;
        for (i, command) in step.commands.iter().enumerate() {
            let mut files = [input.as_ref().map_or(0, |f| f.fd), 1, 2];
            // closed again after the command has got its copy
            let mut open = Vec::from_iter(input.take());
            if i + 1 < step.commands.len() {
                match sys::pipe() {
                    Ok([from, to]) => {
                        input = Some(fs::File { fd: from });
                        open.push(fs::File { fd: to });
                        files[1] = to;
                    }
                    Err(e) => return Err((pids, format!("{e}"))),
                }
            }
            for r in &command.redirects {
                files[r.fd as usize] = match r.to {
                    To::Same(fd) => files[fd as usize],
                    _ => match self.redirect(r) {
                        Ok(file) => {
                            open.push(file);
                            open[open.len() - 1].fd
                        }
                        Err(e) => return Err((pids, e)),
                    },
                };
            }
            let Some((path, first)) = &programs[i] else { continue }; // nothing but "> file"
            let args = first.iter().chain(&commands[i][1..]).map(|a| a.as_str());
            let args: Vec<&str> = args.collect();
            let group = match pids.first() {
                _ if !self.interactive => Group::Same,
                Some(pid) => Group::Join(*pid),
                None => Group::New,
            };
            let front = self.interactive && !step.background;
            match process::spawn(path, &args, files, group, front) {
                Ok(pid) => pids.push(pid),
                Err(e) => return Err((pids, format!("{path}: {e}"))),
            }
        }
        Ok(pids)
    }

    fn wait_for(&mut self, pids: &[u32]) {
        self.status = 0;
        for pid in pids {
            self.status = process::wait(*pid).unwrap_or(status::INTERRUPTED);
        }
        if !self.interactive {
            return self.report("sh");
        }
        process::set_front(process::id());
        if self.status > 255 {
            // it had no chance to clean up: leave the second screen, no marks around what is
            // pasted, no clicks, show the cursor
            print!("\x1b[?1049l\x1b[?2004l\x1b[?1000l\x1b[?1006l\x1b[?25h\x1b[m");
            let _ = sys::terminal(rt::sys_terminal::RAW, 0);
        }
        self.report("sh");
    }

    fn report(&self, who: &str) {
        if self.status == status::INTERRUPTED {
            println!("^C");
        } else if let Some(reason) = status::describe(self.status) {
            rt::eprintln!("{who}: {reason}");
        }
    }

    /// has something ended that was started with & ?
    fn look_after_background(&mut self) {
        while let Ok(Some((pid, status))) = sys::wait(0, false) {
            self.ended(pid, status);
        }
    }

    fn ended(&mut self, pid: u32, status: i32) {
        if let Some(i) = self.background.iter().position(|b| b.0 == pid) {
            let (_, name) = self.background.remove(i);
            let how = match status {
                0 => "done".into(),
                1..=255 => format!("failed with {status}"),
                _ => status::describe(status).unwrap_or("interrupted").to_string(),
            };
            println!("[{pid}] {name}: {how}");
        }
    }

    fn builtin(&mut self, words: &[String]) {
        let arg = words.get(1).map(|a| a.as_str());
        self.status = 0;
        match words[0].as_str() {
            "cd" => {
                let to = arg.unwrap_or("/home");
                if let Err(e) = fs::change_dir(to) {
                    self.fail(&format!("cd: {to}: {e}"));
                }
            }
            "exit" => match arg.map(|a| a.parse()) {
                None => process::exit(0),
                Some(Ok(status)) => process::exit(status),
                Some(Err(_)) => self.fail("exit: the status has to be a number"),
            },
            _ => loop {
                match sys::wait(0, true) {
                    Ok(Some((pid, status))) => self.ended(pid, status),
                    Err(Error::Interrupted) => {
                        process::interrupted();
                        self.status = status::INTERRUPTED;
                        break;
                    }
                    _ => break,
                }
            },
        }
    }
}

/// names that the line could go on with
fn complete(line: &str) -> rt::line::Completion {
    let word = sh::unfinished(line);
    let mut options = Vec::new();
    if word.command && !word.text.contains('/') {
        let programs = fs::list("/bin").unwrap_or_default();
        let names = programs.iter().map(|e| e.name.as_str()).chain(BUILTIN);
        let mut names: Vec<&str> = names.filter(|n| n.starts_with(&word.text)).collect();
        names.sort();
        options.extend(names.iter().map(|n| (sh::quoted(n), n.to_string())));
    }
    if !word.command || options.is_empty() {
        let (dir, start) = match word.text.rfind('/') {
            Some(i) => word.text.split_at(i + 1),
            None => ("", word.text.as_str()),
        };
        let real = match dir.strip_prefix("~/") {
            Some(rest) => format!("/home/{rest}"),
            None if dir.is_empty() => ".".into(),
            None => dir.into(),
        };
        for entry in fs::list(&real).unwrap_or_default() {
            if entry.name.starts_with(start) && (!start.is_empty() || !entry.name.starts_with('.')) {
                let slash = if entry.kind == rt::kind::DIR { "/" } else { "" };
                let dir = match dir.strip_prefix("~/") {
                    Some(rest) => format!("~/{}", sh::quoted(rest)),
                    None => sh::quoted(dir),
                };
                options.push((format!("{dir}{}{slash}", sh::quoted(&entry.name)), entry.name + slash));
            }
        }
    }
    rt::line::Completion { start: word.start, options }
}
