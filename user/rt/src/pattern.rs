//! Searching for text: . is any letter, [a-z] one of these, [^a-z] none of these,
//! ^ and $ the start and the end of a line, and *, + or ? behind something how
//! often it may be there. \d \w \s are digits, letters of words and spaces, any
//! other letter after a \ is just that letter.

use alloc::string::String;
use alloc::vec::Vec;

enum Atom {
    Char(char),
    Any,
    Set(Vec<(char, char)>, bool),
    Start,
    End,
}

struct Part {
    atom: Atom,
    least: usize,
    most: usize,
}

pub struct Pattern {
    parts: Vec<Part>,
    ignore_case: bool,
}

const WORD: [(char, char); 4] = [('a', 'z'), ('A', 'Z'), ('0', '9'), ('_', '_')];
const SPACE: [(char, char); 2] = [(' ', ' '), ('\t', '\r')];

fn lower(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

impl Pattern {
    pub fn new(text: &str, ignore_case: bool) -> Result<Pattern, String> {
        let mut parts: Vec<Part> = Vec::new();
        let mut chars = text.chars().peekable();
        while let Some(c) = chars.next() {
            let atom = match c {
                '.' => Atom::Any,
                '^' if parts.is_empty() => Atom::Start,
                '$' if chars.peek().is_none() => Atom::End,
                '*' | '+' | '?' if !parts.is_empty() => {
                    let part = parts.last_mut().unwrap();
                    (part.least, part.most) = match c {
                        '*' => (0, usize::MAX),
                        '+' => (1, usize::MAX),
                        _ => (0, 1),
                    };
                    continue;
                }
                '[' => {
                    let mut set = Vec::new();
                    let not = chars.next_if_eq(&'^').is_some();
                    loop {
                        let first = match chars.next().ok_or("the ] is missing")? {
                            ']' if !set.is_empty() => break,
                            '\\' => chars.next().ok_or("nothing after the \\")?,
                            c => c,
                        };
                        let mut ahead = chars.clone();
                        let last = match (ahead.next(), ahead.next()) {
                            (Some('-'), Some(last)) if last != ']' => {
                                chars = ahead;
                                last
                            }
                            _ => first,
                        };
                        set.push((first, last));
                    }
                    Atom::Set(set, not)
                }
                '\\' => match chars.next().ok_or("nothing after the \\")? {
                    'd' => Atom::Set([('0', '9')].into(), false),
                    'w' => Atom::Set(WORD.into(), false),
                    's' => Atom::Set(SPACE.into(), false),
                    c => Atom::Char(c),
                },
                c => Atom::Char(c),
            };
            parts.push(Part { atom, least: 1, most: 1 });
        }
        Ok(Pattern { parts, ignore_case })
    }

    /// the first place at or after `from` where it fits, start and end
    pub fn find(&self, text: &[char], from: usize) -> Option<(usize, usize)> {
        (from..=text.len()).find_map(|start| self.fits(&self.parts, text, start).map(|end| (start, end)))
    }

    fn fits(&self, parts: &[Part], text: &[char], at: usize) -> Option<usize> {
        let Some((part, rest)) = parts.split_first() else { return Some(at) };
        match part.atom {
            Atom::Start => return if at == 0 { self.fits(rest, text, at) } else { None },
            Atom::End => return if at == text.len() { self.fits(rest, text, at) } else { None },
            _ => {}
        }
        // as many as possible, then fewer and fewer until the rest fits too
        let count = text[at..].iter().take(part.most).take_while(|c| self.one(&part.atom, **c)).count();
        (part.least..=count).rev().find_map(|n| self.fits(rest, text, at + n))
    }

    fn one(&self, atom: &Atom, c: char) -> bool {
        match atom {
            Atom::Char(x) if self.ignore_case => lower(*x) == lower(c),
            Atom::Char(x) => *x == c,
            Atom::Any => true,
            Atom::Set(set, not) => {
                let has = |c| set.iter().any(|(a, b)| (*a..=*b).contains(&c));
                let upper = || c.to_uppercase().next().unwrap_or(c);
                (has(c) || self.ignore_case && (has(lower(c)) || has(upper()))) != *not
            }
            _ => false,
        }
    }
}
