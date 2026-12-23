//! Source text -> tokens

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Illegal,
    Eof,
    Name,
    Number,
    Str,
    Assign,
    Plus,
    Minus,
    Bang,
    Slash,
    Star,
    Percent,
    Less,
    Greater,
    Equal,
    NotEqual,
    LessEqual,
    GreaterEqual,
    Comma,
    Semicolon,
    LeftParen,
    RightParen,
    LeftBrace,
    RightBrace,
    LeftBracket,
    RightBracket,
    And,
    Or,
    Fn,
    Let,
    If,
    Else,
    While,
    Return,
    Break,
    Continue,
    True,
    False,
    Nil,
}

use Kind::*;

pub const KEYWORDS: [(&str, Kind); 11] = [
    ("fn", Fn),
    ("let", Let),
    ("if", If),
    ("else", Else),
    ("while", While),
    ("return", Return),
    ("break", Break),
    ("continue", Continue),
    ("true", True),
    ("false", False),
    ("nil", Nil),
];

/// two characters first, so that <= isn't taken for <
const SIGNS: [(&str, Kind); 21] = [
    ("==", Equal),
    ("!=", NotEqual),
    ("<=", LessEqual),
    (">=", GreaterEqual),
    ("&&", And),
    ("||", Or),
    ("=", Assign),
    ("+", Plus),
    ("-", Minus),
    ("!", Bang),
    ("/", Slash),
    ("*", Star),
    ("%", Percent),
    ("<", Less),
    (">", Greater),
    (";", Semicolon),
    (",", Comma),
    ("(", LeftParen),
    (")", RightParen),
    ("{", LeftBrace),
    ("}", RightBrace),
];
const BRACKETS: [(&str, Kind); 2] = [("[", LeftBracket), ("]", RightBracket)];

#[derive(Clone, Debug)]
pub struct Token {
    pub kind: Kind,
    /// a string without its quotes, or what is wrong with an illegal one
    pub text: Vec<u8>,
    /// where it starts
    pub line: u32,
}

pub struct Lexer<'a> {
    /// what is still to come
    rest: &'a [u8],
    line: u32,
}

impl<'a> Lexer<'a> {
    pub fn new(source: &'a [u8]) -> Lexer<'a> {
        // a zero byte ends the program
        let end = source.iter().position(|b| *b == 0).unwrap_or(source.len());
        Lexer { rest: &source[..end], line: 1 }
    }

    fn take(&mut self, len: usize) -> &'a [u8] {
        let (taken, rest) = self.rest.split_at(len);
        self.line += taken.iter().filter(|b| **b == b'\n').count() as u32;
        self.rest = rest;
        taken
    }

    fn while_first(&self, from: usize, fits: impl core::ops::Fn(u8) -> bool) -> usize {
        self.rest[from..].iter().take_while(|b| fits(**b)).count()
    }

    pub fn next_token(&mut self) -> Token {
        self.skip_blank();
        let line = self.line;
        let (kind, text) = self.scan();
        Token { kind, text, line }
    }

    /// spaces and any number of // comments
    fn skip_blank(&mut self) {
        loop {
            let len = match self.rest {
                [b' ' | b'\t' | b'\n' | b'\r', ..] => 1,
                [b'/', b'/', ..] => self.while_first(0, |b| b != b'\n'),
                _ => return,
            };
            self.take(len);
        }
    }

    fn scan(&mut self) -> (Kind, Vec<u8>) {
        let Some(&first) = self.rest.first() else { return (Eof, Vec::new()) };
        if first == b'"' {
            return self.string();
        }
        if first.is_ascii_alphabetic() || first == b'_' {
            let len = self.while_first(0, |b| b.is_ascii_alphanumeric() || b == b'_');
            let name = self.take(len);
            let keyword = KEYWORDS.iter().find(|(word, _)| word.as_bytes() == name);
            return (keyword.map_or(Name, |(_, kind)| *kind), name.into());
        }
        if first.is_ascii_digit() {
            return (Number, self.number().into());
        }
        if let Some((sign, kind)) =
            SIGNS.iter().chain(&BRACKETS).find(|(s, _)| self.rest.starts_with(s.as_bytes()))
        {
            return (*kind, self.take(sign.len()).into());
        }
        let (c, len) = decode(self.rest);
        self.take(len);
        (Illegal, format!("unexpected character {}", quote(c)).into())
    }

    fn number(&mut self) -> &'a [u8] {
        let digits = |from| self.while_first(from, |b| b.is_ascii_digit());
        let mut len = digits(0);
        if self.rest.get(len) == Some(&b'.') {
            len += 1 + digits(len + 1);
        }
        // exponent, only when digits really follow: 1e5, 2.5e-3
        if let Some(b'e' | b'E') = self.rest.get(len) {
            let sign = matches!(self.rest.get(len + 1), Some(b'+' | b'-')) as usize;
            let count = digits((len + 1 + sign).min(self.rest.len()));
            if count > 0 {
                len += 1 + sign + count;
            }
        }
        self.take(len)
    }

    /// works on bytes, so any text passes through as it is
    fn string(&mut self) -> (Kind, Vec<u8>) {
        let mut out = Vec::new();
        self.take(1);
        while let Some(&b) = self.rest.first() {
            self.take(1);
            match b {
                b'"' => return (Str, out),
                b'\\' => {
                    let Some(&escaped) = self.rest.first() else { break };
                    self.take(1);
                    out.push(match escaped {
                        b'n' => b'\n',
                        b't' => b'\t',
                        b'r' => b'\r',
                        b'e' => 0x1B,   // escape, for terminal colors
                        other => other, // covers \" and \\
                    });
                }
                b => out.push(b),
            }
        }
        (Illegal, "unterminated string literal".into())
    }
}

/// the first character and its length. bytes that aren't valid count one by one
pub fn decode(bytes: &[u8]) -> (char, usize) {
    for len in 1..=bytes.len().min(4) {
        if let Ok(text) = core::str::from_utf8(&bytes[..len]) {
            return (text.chars().next().unwrap(), len);
        }
    }
    (char::REPLACEMENT_CHARACTER, 1)
}

/// for error messages. shows the code of characters that nobody can see
fn quote(c: char) -> String {
    match c {
        '"' | '\\' => format!("\"\\{c}\""),
        '\x07' => "\"\\a\"".into(),
        '\x08' => "\"\\b\"".into(),
        '\x0B' => "\"\\v\"".into(),
        '\x0C' => "\"\\f\"".into(),
        '\x00'..='\x1F' | '\x7F' => format!("\"\\x{:02x}\"", c as u32),
        c if c.escape_debug().len() > 2 => match c as u32 {
            code @ 0..=0xFFFF => format!("\"\\u{code:04x}\""),
            code => format!("\"\\U{code:08x}\""),
        },
        c => format!("\"{c}\""),
    }
}
