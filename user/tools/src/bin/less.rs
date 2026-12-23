//! less [file]: read a long text page by page
//!
//!   space, page down    next page
//!   b, page up          the one before
//!   arrows, enter, j k  line by line
//!   g, G                to the start, to the end
//!   /text               search, n goes to the next place
//!   q                   done

#![no_std]
#![no_main]

use core::fmt::Write;
use rt::keys::Code;
use rt::pattern::Pattern;
use rt::terminal::{size, Keys, Raw};
use rt::*;

rt::main!(main);

struct Pager {
    lines: Vec<String>,
    /// first line on the screen
    top: usize,
    columns: usize,
    rows: usize,
    search: Option<Pattern>,
    message: String,
}

fn main() -> Result<(), String> {
    let options = options("")?;
    let name = options.inputs()[0];
    let file = fs::File::input(name).about(name)?;
    if name == "-" && file.is_terminal() {
        return Err("which file?".into());
    }
    let text = fs::text(file.read_all().about(name)?);
    if !(fs::File { fd: 1 }).is_terminal() {
        print!("{text}");
        return Ok(());
    }
    // the text may come through a pipe, the keys never do
    let terminal = fs::File::open("/dev/tty").about("/dev/tty")?;
    let (columns, rows) = size();
    let lines = text.lines().map(|l| l.replace('\t', "    ")).collect();
    let mut pager = Pager { lines, top: 0, columns, rows, search: None, message: String::new() };
    let raw = Raw::new();
    print!("\x1b[?1049h\x1b[?25l");
    pager.run(&mut Keys::new(terminal.fd));
    print!("\x1b[?25h\x1b[?1049l");
    io::flush();
    drop(raw);
    Ok(())
}

impl Pager {
    fn page(&self) -> usize {
        self.rows.saturating_sub(1).max(1)
    }

    fn run(&mut self, keys: &mut Keys) {
        loop {
            self.top = self.top.min(self.lines.len().saturating_sub(self.page()));
            self.draw();
            let Ok(key) = keys.next_key() else { return };
            self.message.clear();
            match key.code {
                Code::Char('q') | Code::Escape => return,
                Code::Char('c') if key.ctrl => return,
                Code::Char(' ' | 'f') | Code::PageDown => self.top += self.page(),
                Code::Char('b') | Code::PageUp => self.top = self.top.saturating_sub(self.page()),
                Code::Down | Code::Enter | Code::Char('j') => self.top += 1,
                Code::Up | Code::Char('k') => self.top = self.top.saturating_sub(1),
                Code::Home | Code::Char('g') => self.top = 0,
                Code::End | Code::Char('G') => self.top = self.lines.len(),
                Code::Char('/') => self.ask(keys),
                Code::Char('n') => self.next(self.top + 1),
                Code::Size(columns, rows) => self.resize(columns, rows),
                _ => {}
            }
        }
    }

    fn resize(&mut self, columns: u16, rows: u16) {
        (self.columns, self.rows) = (columns as usize, rows as usize);
    }

    fn draw(&self) {
        let mut out = String::from("\x1b[H");
        for y in 0..self.page() {
            if let Some(line) = self.lines.get(self.top + y) {
                self.line(line, &mut out);
            }
            out.push_str("\x1b[K\n");
        }
        let end = (self.top + self.page()).min(self.lines.len());
        let percent = (end * 100).checked_div(self.lines.len()).unwrap_or(100);
        let _ = if self.message.is_empty() {
            write!(out, "\x1b[7m line {end} of {}, {percent}% \x1b[m\x1b[K", self.lines.len())
        } else {
            write!(out, "{}\x1b[K", self.message)
        };
        print!("{out}");
        io::flush();
    }

    fn line(&self, line: &str, out: &mut String) {
        let letters: Vec<char> = line.chars().filter(|c| !c.is_control()).take(self.columns).collect();
        let mut at = 0;
        if let Some(search) = &self.search {
            while let Some((start, end)) = search.find(&letters, at).filter(|(a, b)| b > a) {
                out.extend(&letters[at..start]);
                out.push_str("\x1b[7m");
                out.extend(&letters[start..end]);
                out.push_str("\x1b[m");
                at = end;
            }
        }
        out.extend(&letters[at..]);
    }

    fn ask(&mut self, keys: &mut Keys) {
        let mut text = String::new();
        loop {
            self.message = format!("/{text}");
            self.draw();
            let Ok(key) = keys.next_key() else { return };
            match key.code {
                Code::Enter => break,
                Code::Backspace if text.pop().is_some() => {}
                Code::Escape | Code::Backspace => return self.message.clear(),
                Code::Size(columns, rows) => self.resize(columns, rows),
                _ => text.extend(key.char()),
            }
        }
        self.message.clear();
        // small letters find both, large ones only large ones
        match Pattern::new(&text, !text.chars().any(char::is_uppercase)) {
            Ok(pattern) => self.search = Some(pattern),
            Err(e) => return self.message = e,
        }
        self.next(self.top);
    }

    fn next(&mut self, from: usize) {
        let Some(search) = &self.search else { return };
        let fits = |line: &String| search.find(&line.chars().collect::<Vec<_>>(), 0).is_some();
        match self.lines.iter().skip(from).position(fits) {
            Some(i) => self.top = from + i,
            None => self.message = "nothing found below".into(),
        }
    }
}
