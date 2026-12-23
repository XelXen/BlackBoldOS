// splits the byte stream into letters, control characters and escape sequences

const MAX_PARAMS: usize = 16;

#[derive(Clone, Copy)]
pub struct Csi {
    params: [u16; MAX_PARAMS],
    pub len: usize,
    /// the ? of private modes, or the space before the last byte
    pub private: u8,
    pub last: u8,
}

impl Csi {
    pub fn get(&self, i: usize) -> usize {
        if i < self.len {
            self.params[i] as usize
        } else {
            0
        }
    }
    /// for numbers where leaving it out or giving 0 means 1
    pub fn count(&self, i: usize) -> usize {
        self.get(i).max(1)
    }
}

pub enum Event {
    Nothing,
    Print(char),
    Control(u8),
    Escape(u8),
    /// details in Parser::csi
    Csi,
    /// broken utf-8, noticed at the byte after it
    BadThenPrint(char),
    BadThenControl(u8),
}

enum State {
    Text,
    Escape,
    Csi,
    /// ESC ( and friends choose a character set. there is only unicode here
    SkipOne,
    /// window titles and such, until BEL or ESC \
    String {
        escape: bool,
    },
}

pub struct Parser {
    state: State,
    pub csi: Csi,
    char: u32,
    missing: u8,
    smallest: u32,
}

impl Parser {
    pub fn new() -> Parser {
        let csi = Csi { params: [0; MAX_PARAMS], len: 0, private: 0, last: 0 };
        Parser { state: State::Text, csi, char: 0, missing: 0, smallest: 0 }
    }

    pub fn feed(&mut self, b: u8) -> Event {
        match self.state {
            State::Text => self.text(b),
            State::Escape => self.escape(b),
            State::Csi => self.csi(b),
            State::SkipOne => {
                self.state = State::Text;
                Event::Nothing
            }
            State::String { escape } => {
                self.state = match b {
                    0x07 => State::Text,
                    b'\\' if escape => State::Text,
                    _ => State::String { escape: b == 0x1B },
                };
                Event::Nothing
            }
        }
    }

    fn text(&mut self, b: u8) -> Event {
        if self.missing > 0 {
            if b & 0xC0 == 0x80 {
                self.char = self.char << 6 | (b & 0x3F) as u32;
                self.missing -= 1;
                if self.missing > 0 {
                    return Event::Nothing;
                }
                let ok = char::from_u32(self.char).filter(|_| self.char >= self.smallest);
                return Event::Print(ok.unwrap_or('\u{FFFD}'));
            }
            self.missing = 0;
            return match self.text(b) {
                Event::Print(c) => Event::BadThenPrint(c),
                Event::Control(b) => Event::BadThenControl(b),
                _ => Event::Print('\u{FFFD}'),
            };
        }
        match b {
            0x1B => {
                self.state = State::Escape;
                Event::Nothing
            }
            0x20..=0x7E => Event::Print(b as char),
            0x00..=0x1F | 0x7F => Event::Control(b),
            0xC2..=0xDF => self.begin(b & 0x1F, 1, 0x80),
            0xE0..=0xEF => self.begin(b & 0x0F, 2, 0x800),
            0xF0..=0xF4 => self.begin(b & 0x07, 3, 0x10000),
            _ => Event::Print('\u{FFFD}'),
        }
    }

    fn begin(&mut self, bits: u8, missing: u8, smallest: u32) -> Event {
        (self.char, self.missing, self.smallest) = (bits as u32, missing, smallest);
        Event::Nothing
    }

    fn escape(&mut self, b: u8) -> Event {
        self.state = State::Text;
        match b {
            b'[' => {
                self.state = State::Csi;
                self.csi = Csi { params: [0; MAX_PARAMS], len: 0, private: 0, last: 0 };
            }
            b']' | b'P' | b'X' | b'^' | b'_' => self.state = State::String { escape: false },
            b'(' | b')' | b'*' | b'+' | b'#' | b'%' | b' ' => self.state = State::SkipOne,
            0x1B => self.state = State::Escape,
            0x00..=0x1F => return Event::Control(b),
            _ => return Event::Escape(b),
        }
        Event::Nothing
    }

    fn csi(&mut self, b: u8) -> Event {
        let c = &mut self.csi;
        match b {
            b'0'..=b'9' => {
                c.len = c.len.max(1);
                let p = &mut c.params[c.len - 1];
                *p = p.saturating_mul(10).saturating_add((b - b'0') as u16);
            }
            b';' | b':' => {
                // both sides of the first ; count, even when they are empty
                c.len = (c.len.max(1) + 1).min(MAX_PARAMS);
            }
            0x3C..=0x3F | 0x20..=0x2F => c.private = b,
            0x40..=0x7E => {
                c.last = b;
                self.state = State::Text;
                return Event::Csi;
            }
            0x1B => self.state = State::Escape,
            0x00..=0x1F => return Event::Control(b),
            _ => self.state = State::Text,
        }
        Event::Nothing
    }
}
