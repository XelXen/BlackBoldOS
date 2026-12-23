// ps/2 keyboard, us layout. keys turn into the same bytes that a terminal at the
// other end of the serial line would send, so programs can't tell the difference

use crate::cpu::{inb, outb};
use crate::lock::IrqLock;
use crate::{apic, idt, screen, tty};

const DATA: u16 = 0x60;
const STATUS: u16 = 0x64;
const COMMAND: u16 = 0x64;
const OUTPUT_FULL: u8 = 1;
const INPUT_FULL: u8 = 2;

const PLAIN: &[u8; 58] = b"\0\x1b1234567890-=\x7f\tqwertyuiop[]\r\0asdfghjkl;'`\0\\zxcvbnm,./\0*\0 ";
const SHIFTED: &[u8; 58] = b"\0\x1b!@#$%^&*()_+\x7f\tQWERTYUIOP{}\r\0ASDFGHJKL:\"~\0|ZXCVBNM<>?\0*\0 ";
/// scancodes 0x47 to 0x53, with num lock on
const KEYPAD: &[u8; 13] = b"789-456+1230.";

#[derive(Default)]
struct Keyboard {
    extended: bool,
    shift: u8, // one bit per side
    ctrl: u8,
    alt: bool,
    caps: bool,
    num: bool,
}

static KEYBOARD: IrqLock<Keyboard> =
    IrqLock::new(Keyboard { extended: false, shift: 0, ctrl: 0, alt: false, caps: false, num: false });

fn wait(bit: u8, value: u8) -> bool {
    (0..100_000).any(|_| unsafe { inb(STATUS) } & bit == value)
}

fn send(port: u16, value: u8) {
    if wait(INPUT_FULL, 0) {
        unsafe { outb(port, value) };
    }
}

pub fn init() {
    unsafe {
        if inb(STATUS) == 0xFF {
            println!("keyboard: no ps/2 controller, only serial input");
            return;
        }
        send(COMMAND, 0xAD); // both ports off while we look at the settings
        send(COMMAND, 0xA7);
        while inb(STATUS) & OUTPUT_FULL != 0 {
            inb(DATA);
        }
        send(COMMAND, 0x20);
        let config = if wait(OUTPUT_FULL, OUTPUT_FULL) { inb(DATA) } else { 0 };
        send(COMMAND, 0x60);
        send(DATA, config & !(1 << 1 | 1 << 4) | 1 << 0 | 1 << 6); // irq 1, old scancodes
        send(COMMAND, 0xAE);
        send(DATA, 0xF4); // start sending keys
        if wait(OUTPUT_FULL, OUTPUT_FULL) {
            inb(DATA); // it says ok
        }
    }
    apic::route(1, idt::KEYBOARD);
}

pub fn interrupt() {
    while unsafe { inb(STATUS) } & OUTPUT_FULL != 0 {
        let code = unsafe { inb(DATA) };
        KEYBOARD.lock().key(code);
    }
}

impl Keyboard {
    fn key(&mut self, code: u8) {
        if code == 0xE0 {
            self.extended = true;
            return;
        }
        let extended = core::mem::take(&mut self.extended);
        let down = code & 0x80 == 0;
        let code = code & 0x7F;
        match (code, extended) {
            (0x2A, false) => self.shift = self.shift & !1 | down as u8,
            (0x36, false) => self.shift = self.shift & !2 | (down as u8) << 1,
            (0x1D, false) => self.ctrl = self.ctrl & !1 | down as u8,
            (0x1D, true) => self.ctrl = self.ctrl & !2 | (down as u8) << 1,
            (0x38, _) => self.alt = down,
            _ if !down => {}
            (0x3A, _) => self.caps = !self.caps,
            (0x45, false) => self.num = !self.num,
            _ => self.press(code, extended),
        }
    }

    fn press(&mut self, code: u8, extended: bool) {
        let shift = self.shift != 0;
        if shift && (code == 0x49 || code == 0x51) && (extended || !self.num) {
            return screen::scroll_back(code == 0x49);
        }
        match (code, extended) {
            (0x1C, true) => self.char(b'\r'),
            (0x35, true) => self.char(b'/'),
            (0x0F, _) if shift => tty::input(b"\x1b[Z"),
            (0x47..=0x53, false) if self.num || matches!(code, 0x4A | 0x4E | 0x4C) => {
                self.char(KEYPAD[code as usize - 0x47])
            }
            (0x47..=0x53, _) | (0x3B..=0x44, false) | (0x57 | 0x58, false) => self.special(code),
            (0x56, false) => self.char(if shift { b'>' } else { b'<' }),
            (0x00..=0x39, false) => {
                let plain = PLAIN[code as usize];
                let shift = shift ^ (self.caps && plain.is_ascii_lowercase());
                self.char(if shift { SHIFTED[code as usize] } else { plain })
            }
            _ => {}
        }
    }

    fn char(&self, c: u8) {
        if c == 0 {
            return;
        }
        let c = match c {
            _ if self.ctrl == 0 => c,
            b'a'..=b'z' | b'A'..=b'Z' | b'[' | b'\\' | b']' | b'^' | b'_' | b'@' => c & 0x1F,
            b' ' | b'2' => 0,
            b'/' | b'-' => 0x1F,
            0x7F => 0x08,
            _ => c,
        };
        if self.alt {
            tty::input(&[0x1B, c]);
        } else {
            tty::input(&[c]);
        }
    }

    /// arrows, F keys and so on, the way xterm sends them
    fn special(&self, code: u8) {
        let (number, letter) = match code {
            0x48 => (1, b'A'),
            0x50 => (1, b'B'),
            0x4D => (1, b'C'),
            0x4B => (1, b'D'),
            0x47 => (1, b'H'),
            0x4F => (1, b'F'),
            0x52 => (2, b'~'),
            0x53 => (3, b'~'),
            0x49 => (5, b'~'),
            0x51 => (6, b'~'),
            0x3B..=0x3E => (1, b'P' + code - 0x3B),  // F1 to F4
            0x3F => (15, b'~'),                      // F5
            0x40..=0x44 => (17 + code - 0x40, b'~'), // F6 to F10
            0x57 | 0x58 => (23 + code - 0x57, b'~'), // F11, F12
            _ => return,
        };
        let mut out = [0u8; 16];
        let mut len = 0;
        let mut put = |bytes: &[u8]| {
            out[len..len + bytes.len()].copy_from_slice(bytes);
            len += bytes.len();
        };
        let held = 1 + (self.shift != 0) as u8 + self.alt as u8 * 2 + (self.ctrl != 0) as u8 * 4;
        let digits = [b'0' + number / 10, b'0' + number % 10];
        let digits = if number >= 10 { &digits[..] } else { &digits[1..] };
        if (b'P'..=b'S').contains(&letter) && held == 1 {
            put(b"\x1bO");
        } else {
            put(b"\x1b[");
            if letter == b'~' || held > 1 {
                put(digits);
            }
            if held > 1 {
                put(&[b';', b'0' + held]);
            }
        }
        put(&[letter]);
        tty::input(&out[..len]);
    }
}
