//! What the letters of a line mean, so that they can have different colors

use alloc::string::String;
use alloc::vec::Vec;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Class {
    Plain,
    Keyword,
    /// true, nil and numbers
    Constant,
    /// what comes with the language
    Builtin,
    /// a function is called or defined
    Name,
    Text,
    Comment,
}

/// how a line starts
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum State {
    Normal,
    /// inside of a string with this quote
    Text(char),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Language {
    Plain,
    Crisp,
    Shell,
}

impl Language {
    pub fn of(path: &str) -> Language {
        match path.rsplit('.').next() {
            Some("crisp") => Language::Crisp,
            Some("sh") => Language::Shell,
            _ => Language::Plain,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Language::Plain => "text",
            Language::Crisp => "crisp",
            Language::Shell => "shell",
        }
    }

    pub fn comment(self) -> Option<&'static str> {
        match self {
            Language::Plain => None,
            Language::Crisp => Some("//"),
            Language::Shell => Some("#"),
        }
    }

    /// words that can be completed
    pub fn words(self) -> Vec<&'static str> {
        if self != Language::Crisp {
            return Vec::new();
        }
        let keywords = crisp::lexer::KEYWORDS.iter().map(|(word, _)| *word);
        keywords.chain(crisp::builtins::BUILTINS.iter().map(|b| b.name)).collect()
    }

    /// one class for every letter of the line, gives how the next line starts
    pub fn paint(self, line: &[char], start: State, classes: &mut Vec<Class>) -> State {
        classes.clear();
        if self == Language::Plain {
            classes.resize(line.len(), Class::Plain);
            return State::Normal;
        }
        let mut state = start;
        // the shell runs the first word of every command
        let mut command = true;
        while classes.len() < line.len() {
            let rest = &line[classes.len()..];
            let (len, class) = match state {
                State::Text(quote) => {
                    let (len, closed) = self.string(rest, quote);
                    if closed {
                        state = State::Normal;
                    }
                    (len, Class::Text)
                }
                State::Normal if rest[0] == '"' || rest[0] == '\'' && self == Language::Shell => {
                    state = State::Text(rest[0]);
                    command = false;
                    (1, Class::Text)
                }
                State::Normal if self == Language::Crisp => crisp(rest),
                State::Normal => {
                    shell(rest, classes.last().is_none_or(|_| before(line, classes.len())), &mut command)
                }
            };
            classes.resize(classes.len() + len, class);
        }
        state
    }

    /// how much of this belongs to the string, and if it ends there
    fn string(self, rest: &[char], quote: char) -> (usize, bool) {
        let mut at = 0;
        while at < rest.len() {
            if rest[at] == quote {
                return (at + 1, true);
            }
            at += if rest[at] == '\\' && quote == '"' { 2 } else { 1 };
        }
        (rest.len(), false)
    }
}

fn before(line: &[char], at: usize) -> bool {
    matches!(line[at - 1], ' ' | '\t' | ';')
}

fn count(rest: &[char], fits: impl Fn(char) -> bool) -> usize {
    rest.iter().take_while(|c| fits(**c)).count()
}

fn crisp(rest: &[char]) -> (usize, Class) {
    match rest[0] {
        '/' if rest.get(1) == Some(&'/') => (rest.len(), Class::Comment),
        '0'..='9' => {
            let mut len = count(rest, |c| c.is_ascii_digit() || c == '.');
            if let Some('e' | 'E') = rest.get(len) {
                let sign = matches!(rest.get(len + 1), Some('+' | '-')) as usize;
                let digits = count(rest.get(len + 1 + sign..).unwrap_or(&[]), |c| c.is_ascii_digit());
                if digits > 0 {
                    len += 1 + sign + digits;
                }
            }
            (len, Class::Constant)
        }
        c if c.is_ascii_alphabetic() || c == '_' => {
            let len = count(rest, |c| c.is_ascii_alphanumeric() || c == '_');
            let word: String = rest[..len].iter().collect();
            let after = len + count(&rest[len..], |c| c == ' ');
            let class = match &word[..] {
                "true" | "false" | "nil" => Class::Constant,
                word if crisp::lexer::KEYWORDS.iter().any(|(k, _)| *k == word) => Class::Keyword,
                word if crisp::builtins::find(word).is_some() => Class::Builtin,
                _ if rest.get(after) == Some(&'(') => Class::Name,
                _ => Class::Plain,
            };
            (len, class)
        }
        _ => (1, Class::Plain),
    }
}

fn shell(rest: &[char], start: bool, command: &mut bool) -> (usize, Class) {
    match rest[0] {
        '#' if start => (rest.len(), Class::Comment),
        ' ' | '\t' => (1, Class::Plain),
        '|' | '&' | ';' => {
            *command = true;
            (1, Class::Keyword)
        }
        '<' | '>' => (1, Class::Keyword),
        '$' => (
            1 + count(&rest[1..], |c| c.is_ascii_alphanumeric() || c == '?').max(1).min(rest.len() - 1),
            Class::Constant,
        ),
        _ => {
            let len =
                count(rest, |c| !matches!(c, ' ' | '\t' | '|' | '&' | ';' | '<' | '>' | '"' | '\'' | '$'));
            let class = if core::mem::take(command) { Class::Builtin } else { Class::Plain };
            (len.max(1), class)
        }
    }
}
