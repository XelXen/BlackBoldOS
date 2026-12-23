//! What was typed -> what should be started. Doesn't start anything itself, see
//! main.rs for that.

#![cfg_attr(not(test), no_std)]

extern crate alloc;

#[cfg(test)]
mod tests;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::iter::Peekable;
use core::str::Chars;

/// part of a word
#[derive(Clone, Debug, PartialEq)]
pub enum Piece {
    /// wildcards in here count
    Plain(String),
    /// this is meant literally
    Quoted(String),
    /// $1 and so on, or $? for how the last command went
    Value(char),
}

pub type Word = Vec<Piece>;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum To {
    Read,
    Write,
    Append,
    /// 2>&1
    Same(u32),
}

/// `< file`, `> file` and so on
#[derive(Clone, Debug, PartialEq)]
pub struct Redirect {
    pub fd: u32,
    pub to: To,
    pub file: Word,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Command {
    pub words: Vec<Word>,
    pub redirects: Vec<Redirect>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum When {
    Always,
    /// after &&
    Success,
    /// after ||
    Failure,
}

/// commands connected with pipes
#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    pub when: When,
    pub commands: Vec<Command>,
    /// ended with &
    pub background: bool,
}

pub fn parse(line: &str) -> Result<Vec<Step>, String> {
    let mut chars = line.chars().peekable();
    let mut steps = Vec::new();
    let mut when = When::Always;
    let mut step = Step { when, commands: Vec::new(), background: false };
    let mut command = Command::default();
    loop {
        while chars.next_if(|c| c.is_whitespace()).is_some() {}
        let empty = command == Command::default();
        let next = chars.peek().copied();
        match next {
            // a comment takes the rest of the line
            Some('#') => chars.by_ref().for_each(drop),
            None | Some(';' | '&' | '|') => {
                chars.next();
                let double = next.is_some_and(|c| c != ';' && chars.next_if_eq(&c).is_some());
                let pipe = next == Some('|') && !double;
                if empty {
                    let needed = !step.commands.is_empty() || when != When::Always;
                    match next {
                        None if needed => return Err("something is missing at the end".into()),
                        None => return Ok(steps),
                        Some(c) => return Err(format!("there is no command before the {c}")),
                    }
                }
                step.commands.push(core::mem::take(&mut command));
                if pipe {
                    continue;
                }
                step.when = when;
                step.background = next == Some('&') && !double;
                steps.push(step);
                step = Step { when, commands: Vec::new(), background: false };
                when = match (next, double) {
                    (None, _) => return Ok(steps),
                    (Some('&'), true) => When::Success,
                    (Some('|'), true) => When::Failure,
                    _ => When::Always,
                };
            }
            Some('<' | '>') => redirect(&mut chars, None, &mut command)?,
            Some(digit @ '0'..='2') if matches!(second(&chars), Some('<' | '>')) => {
                chars.next();
                redirect(&mut chars, digit.to_digit(10), &mut command)?
            }
            Some(_) => command.words.push(word(&mut chars)?),
        }
    }
}

fn second(chars: &Peekable<Chars>) -> Option<char> {
    chars.clone().nth(1)
}

fn redirect(chars: &mut Peekable<Chars>, fd: Option<u32>, command: &mut Command) -> Result<(), String> {
    let read = chars.next() == Some('<');
    let mut to = if read { To::Read } else { To::Write };
    if !read && chars.next_if_eq(&'>').is_some() {
        to = To::Append;
    }
    let fd = fd.unwrap_or(!read as u32);
    if chars.next_if_eq(&'&').is_some() {
        let same = chars.next().and_then(|c| c.to_digit(3));
        to = To::Same(same.ok_or("after >& there has to be 0, 1 or 2")?);
        command.redirects.push(Redirect { fd, to, file: Vec::new() });
        return Ok(());
    }
    while chars.next_if(|c| c.is_whitespace()).is_some() {}
    let file = word(chars)?;
    if file.is_empty() {
        return Err(format!("which file? there is none after the {}", if read { '<' } else { '>' }));
    }
    command.redirects.push(Redirect { fd, to, file });
    Ok(())
}

fn word(chars: &mut Peekable<Chars>) -> Result<Word, String> {
    let mut word = Word::new();
    let mut plain = String::new();
    let flush = |plain: &mut String, word: &mut Word| {
        if !plain.is_empty() {
            word.push(Piece::Plain(core::mem::take(plain)));
        }
    };
    while let Some(c) = chars.next_if(|c| !c.is_whitespace() && !";&|<>".contains(*c)) {
        match c {
            '\\' => {
                flush(&mut plain, &mut word);
                word.push(Piece::Quoted(chars.next().ok_or("nothing after the last \\")?.into()));
            }
            '\'' => {
                flush(&mut plain, &mut word);
                let mut text = String::new();
                loop {
                    match chars.next().ok_or("the closing ' is missing")? {
                        '\'' => break,
                        c => text.push(c),
                    }
                }
                word.push(Piece::Quoted(text));
            }
            '"' => {
                flush(&mut plain, &mut word);
                let mut text = String::new();
                loop {
                    match chars.next().ok_or("the closing \" is missing")? {
                        '"' => break,
                        '\\' => {
                            let next = chars.next().ok_or("the closing \" is missing")?;
                            if !"\"\\$".contains(next) {
                                text.push('\\');
                            }
                            text.push(next);
                        }
                        '$' if value(chars.peek()) => {
                            word.push(Piece::Quoted(core::mem::take(&mut text)));
                            word.push(Piece::Value(chars.next().unwrap()));
                        }
                        c => text.push(c),
                    }
                }
                word.push(Piece::Quoted(text));
            }
            '$' if value(chars.peek()) => {
                flush(&mut plain, &mut word);
                word.push(Piece::Value(chars.next().unwrap()));
            }
            c => plain.push(c),
        }
    }
    flush(&mut plain, &mut word);
    Ok(word)
}

fn value(c: Option<&char>) -> bool {
    c.is_some_and(|c| c.is_ascii_digit() || *c == '?')
}

/// the word with everything filled in, as a pattern for rt::glob
pub fn pattern(word: &Word, value: &dyn Fn(char) -> String) -> String {
    let mut out = String::new();
    let literal = |out: &mut String, text: &str| {
        for c in text.chars() {
            if "*?[]\\".contains(c) {
                out.push('\\');
            }
            out.push(c);
        }
    };
    for (i, piece) in word.iter().enumerate() {
        match piece {
            Piece::Plain(text) => match text.strip_prefix('~') {
                Some(rest) if i == 0 && (rest.is_empty() && word.len() == 1 || rest.starts_with('/')) => {
                    out.push_str("/home");
                    out.push_str(rest);
                }
                _ => out.push_str(text),
            },
            Piece::Quoted(text) => literal(&mut out, text),
            Piece::Value(name) => literal(&mut out, &value(*name)),
        }
    }
    out
}

/// for completion
#[derive(Debug, PartialEq)]
pub struct Unfinished {
    /// where the last word starts, in characters
    pub start: usize,
    /// what it says without quotes
    pub text: String,
    /// it is the name of a command
    pub command: bool,
}

/// the word that the line ends with, it may be empty
pub fn unfinished(line: &str) -> Unfinished {
    let mut last = Unfinished { start: 0, text: String::new(), command: true };
    let mut quote = None;
    let mut in_word = false;
    // the word after > is a file, even if the command is still to come
    let mut file = false;
    let mut had_command = false;
    let mut chars = line.chars().enumerate();
    while let Some((i, c)) = chars.next() {
        let separator = quote.is_none() && (c.is_whitespace() || ";&|<>".contains(c));
        if separator {
            if in_word {
                had_command |= !file;
                file = false;
            }
            match c {
                ';' | '&' | '|' => (had_command, file) = (false, false),
                '<' | '>' => file = true,
                _ => {}
            }
            in_word = false;
            last = Unfinished { start: i + 1, text: String::new(), command: !had_command && !file };
            continue;
        }
        in_word = true;
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (None, '\'' | '"') => quote = Some(c),
            (None | Some('"'), '\\') => last.text.extend(chars.next().map(|(_, c)| c)),
            _ => last.text.push(c),
        }
    }
    last
}

/// so that it means exactly this when it is typed
pub fn quoted(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if c.is_whitespace() || ";&|<>'\"\\$*?[]#".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}
