//! What arrives from the terminal -> which key it was

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Code {
    Char(char),
    Enter,
    Tab,
    Backspace,
    Escape,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    Insert,
    Delete,
    F(u8),
    /// everything until PasteEnd was not typed by hand
    PasteStart,
    PasteEnd,
    /// the terminal has a new size, columns and rows
    Size(u16, u16),
    /// the left button of a mouse, for programs that asked for it with ESC [ ? 1000 h and
    /// ESC [ ? 1006 h. column and row, the first ones are 0
    Click(u16, u16),
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Key {
    pub code: Code,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
}

impl Key {
    pub fn new(code: Code) -> Key {
        Key { code, ctrl: false, alt: false, shift: false }
    }

    /// a letter without ctrl or alt
    pub fn char(&self) -> Option<char> {
        match self.code {
            Code::Char(c) if !self.ctrl && !self.alt => Some(c),
            _ => None,
        }
    }

    /// the letter that was pressed together with ctrl
    pub fn ctrl(&self) -> Option<char> {
        match self.code {
            Code::Char(c) if self.ctrl && !self.alt => Some(c),
            _ => None,
        }
    }
}

/// the first key and how many bytes it took. None: there has to be more to come.
/// if nothing does, it was the escape key
pub fn parse(bytes: &[u8]) -> Option<(Key, usize)> {
    use Code::*;
    let plain = |code, len| Some((Key::new(code), len));
    let ctrl = |code, len| Some((Key { ctrl: true, ..Key::new(code) }, len));
    match *bytes.first()? {
        b'\r' | b'\n' => plain(Enter, 1),
        b'\t' => plain(Tab, 1),
        0x7F => plain(Backspace, 1),
        0x08 => ctrl(Backspace, 1),
        0 => ctrl(Char(' '), 1),
        0x1B => escape(bytes),
        c @ 1..=0x1A => ctrl(Char((c + 0x60) as char), 1),
        c @ 0x1C..=0x1F => ctrl(Char((c + 0x40) as char), 1),
        c @ 0x20..=0x7E => plain(Char(c as char), 1),
        first => {
            let len = match first {
                0xC2..=0xDF => 2,
                0xE0..=0xEF => 3,
                0xF0..=0xF4 => 4,
                _ => return plain(Unknown, 1),
            };
            let follow = bytes[1..].iter().take(len - 1).take_while(|b| **b & 0xC0 == 0x80).count();
            if 1 + follow == bytes.len() && follow < len - 1 {
                return None;
            }
            let c = core::str::from_utf8(&bytes[..1 + follow]).ok().and_then(|s| s.chars().next());
            plain(c.map_or(Unknown, Char), 1 + follow)
        }
    }
}

fn escape(bytes: &[u8]) -> Option<(Key, usize)> {
    use Code::*;
    let (kind, rest) = (*bytes.get(1)?, &bytes[2..]);
    if kind == b'O' {
        let code = letter(*rest.first()?);
        return Some((Key::new(code), 3));
    }
    if kind != b'[' {
        if kind == 0x1B {
            return Some((Key::new(Escape), 1));
        }
        let (key, len) = parse(&bytes[1..])?;
        return Some((Key { alt: true, ..key }, 1 + len));
    }
    let end = rest.iter().position(|b| (0x40..=0x7E).contains(b) || *b == 0x1B);
    let Some(end) = end else {
        // nothing sensible is that long
        return if rest.len() < 32 { None } else { Some((Key::new(Unknown), bytes.len())) };
    };
    if rest[end] == 0x1B {
        return Some((Key::new(Unknown), 2 + end)); // broken off, the next one starts here
    }
    let is_mouse = rest[0] == b'<';
    let mut numbers = [0u16; 3];
    for (n, text) in numbers.iter_mut().zip(rest[is_mouse as usize..end].split(|b| *b == b';')) {
        *n = core::str::from_utf8(text).ok().and_then(|t| t.parse().ok()).unwrap_or(0);
    }
    let code = match (rest[end], numbers[0]) {
        (b'M', 0) if is_mouse => Click(numbers[1].saturating_sub(1), numbers[2].saturating_sub(1)),
        _ if is_mouse => Unknown,
        (b'~', 1 | 7) => Home,
        (b'~', 2) => Insert,
        (b'~', 3) => Delete,
        (b'~', 4 | 8) => End,
        (b'~', 5) => PageUp,
        (b'~', 6) => PageDown,
        (b'~', n @ 11..=15) => F(n as u8 - 10),
        (b'~', n @ 17..=21) => F(n as u8 - 11),
        (b'~', n @ 23..=24) => F(n as u8 - 12),
        (b'~', 200) => PasteStart,
        (b'~', 201) => PasteEnd,
        (b't', 8) => Size(numbers[2], numbers[1]),
        (b'Z', _) => Tab,
        (c, _) => letter(c),
    };
    let is_place = is_mouse || matches!(code, Size(..));
    let held = if is_place { 0 } else { numbers[1].saturating_sub(1) };
    let shift = held & 1 != 0 || rest[end] == b'Z';
    Some((Key { code, shift, alt: held & 2 != 0, ctrl: held & 4 != 0 }, 2 + end + 1))
}

fn letter(c: u8) -> Code {
    match c {
        b'A' => Code::Up,
        b'B' => Code::Down,
        b'C' => Code::Right,
        b'D' => Code::Left,
        b'H' => Code::Home,
        b'F' => Code::End,
        b'P'..=b'S' => Code::F(c - b'P' + 1),
        _ => Code::Unknown,
    }
}
