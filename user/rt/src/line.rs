//! Editing one line, like at the prompt of the shell. Takes keys and tells what has
//! to be written to the terminal.

use crate::keys::{Code, Key};
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::Write;

pub struct Line<'a> {
    /// may contain colors
    prompt: &'a str,
    prompt_len: usize,
    columns: usize,
    text: Vec<char>,
    cursor: usize,
    /// where the terminal's cursor is, counted from the row with the prompt
    row: usize,
    history: &'a [String],
    /// which line of the history this is, its length means a new one
    at: usize,
    /// what was typed before going through the history
    typed: Vec<char>,
    /// cut with ctrl-k and friends, ctrl-y brings it back
    cut: Vec<char>,
}

/// how a line ended
#[derive(Debug, PartialEq)]
pub enum End {
    Line(String),
    /// ctrl-c
    Interrupted,
    /// ctrl-d on an empty line
    Eof,
}

/// possible endings for what was typed so far
#[derive(Default)]
pub struct Completion {
    /// the word that gets replaced starts here, counted in characters
    pub start: usize,
    /// (text that goes there, name to show)
    pub options: Vec<(String, String)>,
}

/// characters that show up, everything but escape sequences
fn visible(text: &str) -> usize {
    let mut chars = text.chars();
    let mut count = 0;
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            chars.find(char::is_ascii_alphabetic);
        } else {
            count += 1;
        }
    }
    count
}

impl<'a> Line<'a> {
    pub fn new(prompt: &'a str, columns: usize, history: &'a [String], out: &mut String) -> Line<'a> {
        out.push_str(prompt);
        Line {
            prompt,
            prompt_len: visible(prompt),
            columns: columns.max(2),
            text: Vec::new(),
            cursor: 0,
            row: 0,
            history,
            at: history.len(),
            typed: Vec::new(),
            cut: Vec::new(),
        }
    }

    pub fn key(
        &mut self,
        key: Key,
        complete: &mut dyn FnMut(&str) -> Completion,
        out: &mut String,
    ) -> Option<End> {
        let word = key.ctrl || key.alt;
        match key.code {
            Code::Char(c) if !word => return self.insert(c, out),
            Code::Enter => {
                self.finish(out);
                return Some(End::Line(self.text.iter().collect()));
            }
            Code::Char('c') if key.ctrl => {
                self.finish(out);
                return Some(End::Interrupted);
            }
            Code::Char('d') if key.ctrl => {
                if self.text.is_empty() {
                    self.finish(out);
                    return Some(End::Eof);
                }
                self.delete(self.cursor, self.cursor + 1);
            }
            Code::Backspace if !word => self.delete(self.cursor.saturating_sub(1), self.cursor),
            Code::Delete => self.delete(self.cursor, self.cursor + 1),
            Code::Backspace => self.cut(self.word_left(), self.cursor),
            Code::Char('w') if key.ctrl => self.cut(self.word_left(), self.cursor),
            Code::Char('k') if key.ctrl => self.cut(self.cursor, self.text.len()),
            Code::Char('u') if key.ctrl => self.cut(0, self.cursor),
            Code::Char('y') if key.ctrl => {
                let cut = self.cut.clone();
                self.text.splice(self.cursor..self.cursor, cut);
                self.cursor += self.cut.len();
            }
            Code::Left if word => self.cursor = self.word_left(),
            Code::Right if word => self.cursor = self.word_right(),
            Code::Char('b') if key.alt => self.cursor = self.word_left(),
            Code::Char('f') if key.alt => self.cursor = self.word_right(),
            Code::Left | Code::Char('b') => self.cursor = self.cursor.saturating_sub(1),
            Code::Right | Code::Char('f') => self.cursor = (self.cursor + 1).min(self.text.len()),
            Code::Home | Code::Char('a') => self.cursor = 0,
            Code::End | Code::Char('e') => self.cursor = self.text.len(),
            Code::Up | Code::Char('p') => self.older(),
            Code::Down | Code::Char('n') => self.newer(),
            Code::Tab => self.complete(complete, out),
            Code::Char('l') if key.ctrl => {
                out.push_str("\x1b[H\x1b[2J");
                self.row = 0;
            }
            Code::Size(columns, _) => self.columns = (columns as usize).max(2),
            _ => return None,
        }
        self.draw(out);
        None
    }

    fn insert(&mut self, c: char, out: &mut String) -> Option<End> {
        self.text.insert(self.cursor, c);
        self.cursor += 1;
        let end = self.prompt_len + self.text.len();
        if self.cursor == self.text.len() && !end.is_multiple_of(self.columns) {
            out.push(c); // the usual case, no need to draw everything again
        } else {
            self.draw(out);
        }
        None
    }

    fn delete(&mut self, from: usize, to: usize) {
        self.text.drain(from.min(self.text.len())..to.min(self.text.len()));
        self.cursor = from.min(self.text.len());
    }

    fn cut(&mut self, from: usize, to: usize) {
        if from < to {
            self.cut = self.text[from..to].to_vec();
            self.delete(from, to);
        }
    }

    fn word_left(&self) -> usize {
        let before = &self.text[..self.cursor];
        let end = before.iter().rposition(|c| c.is_alphanumeric()).map_or(0, |i| i + 1);
        before[..end].iter().rposition(|c| !c.is_alphanumeric()).map_or(0, |i| i + 1)
    }

    fn word_right(&self) -> usize {
        let len = self.text.len();
        let start = (self.cursor..len).find(|&i| self.text[i].is_alphanumeric()).unwrap_or(len);
        (start..len).find(|&i| !self.text[i].is_alphanumeric()).unwrap_or(len)
    }

    // ---- history. only lines that start with what was typed ----

    fn matches(&self, line: &str) -> bool {
        let mut chars = line.chars();
        self.typed.iter().all(|c| chars.next() == Some(*c))
    }

    fn older(&mut self) {
        if self.at == self.history.len() {
            self.typed = self.text.clone();
        }
        let current: String = self.text.iter().collect();
        let found =
            (0..self.at).rev().find(|&i| self.matches(&self.history[i]) && self.history[i] != current);
        if let Some(i) = found {
            self.at = i;
            self.text = self.history[i].chars().collect();
        }
        self.cursor = self.text.len();
    }

    fn newer(&mut self) {
        if self.at == self.history.len() {
            return;
        }
        let current: String = self.text.iter().collect();
        let mut rest = self.at + 1..self.history.len();
        self.at = rest
            .find(|&i| self.matches(&self.history[i]) && self.history[i] != current)
            .unwrap_or(self.history.len());
        self.text = match self.history.get(self.at) {
            Some(line) => line.chars().collect(),
            None => self.typed.clone(),
        };
        self.cursor = self.text.len();
    }

    // ---- completion ----

    fn complete(&mut self, complete: &mut dyn FnMut(&str) -> Completion, out: &mut String) {
        let before: String = self.text[..self.cursor].iter().collect();
        let Completion { start, options } = complete(&before);
        let Some((first, _)) = options.first() else { return };
        // as much as all of them have in common
        let mut common: Vec<char> = first.chars().collect();
        for (text, _) in &options[1..] {
            let same = common.iter().zip(text.chars()).take_while(|(a, b)| **a == *b).count();
            common.truncate(same);
        }
        if options.len() == 1 && !matches!(common.last(), Some('/' | '(')) {
            common.push(' ');
        }
        if self.text[start..self.cursor] != common[..] && common.len() >= self.cursor - start {
            self.text.splice(start..self.cursor, common.iter().copied());
            self.cursor = start + common.len();
        } else if options.len() > 1 {
            // no progress, so show what there is
            self.jump_to_end(out);
            out.push_str("\r\n");
            let width = options.iter().map(|(_, name)| name.chars().count() + 2).max().unwrap_or(1);
            let per_row = (self.columns / width).max(1);
            for row in options.chunks(per_row) {
                for (_, name) in row {
                    let _ = write!(out, "{name:width$}");
                }
                out.truncate(out.trim_end_matches(' ').len());
                out.push_str("\r\n");
            }
            self.row = 0;
        }
    }

    // ---- output ----

    /// all of it again, with the cursor in the right place
    fn draw(&mut self, out: &mut String) {
        if self.row > 0 {
            let _ = write!(out, "\x1b[{}A", self.row);
        }
        out.push('\r');
        out.push_str(self.prompt);
        out.extend(&self.text);
        let end = self.prompt_len + self.text.len();
        if end > 0 && end.is_multiple_of(self.columns) {
            out.push_str("\r\n"); // otherwise the cursor hangs behind the last column
        }
        out.push_str("\x1b[J");
        self.row = end / self.columns;
        self.go(self.prompt_len + self.cursor, out);
    }

    /// from the row that the cursor is in
    fn go(&mut self, to: usize, out: &mut String) {
        let (row, column) = (to / self.columns, to % self.columns);
        match (self.row, row) {
            (from, to) if from > to => write!(out, "\x1b[{}A", from - to),
            (from, to) if from < to => write!(out, "\x1b[{}B", to - from),
            _ => Ok(()),
        }
        .ok();
        out.push('\r');
        if column > 0 {
            let _ = write!(out, "\x1b[{column}C");
        }
        self.row = row;
    }

    fn jump_to_end(&mut self, out: &mut String) {
        if self.cursor < self.text.len() {
            self.go(self.prompt_len + self.text.len(), out);
        }
    }

    fn finish(&mut self, out: &mut String) {
        self.jump_to_end(out);
        out.push_str("\r\n");
    }
}
