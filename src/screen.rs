// draws the terminal into the framebuffer, only the cells that changed

use crate::lock::Lock;
use crate::{limine, time};
use alloc::string::String;
use alloc::vec::Vec;
use alloc::{format, vec};
use core::sync::atomic::{AtomicBool, AtomicIsize, Ordering::Relaxed};
use term::{Cell, Shape, Term, BOLD, DIM, REVERSE, STRIKE, UNDERLINE};

const BACKGROUND: u32 = 0x08080C;
const FOREGROUND: u32 = 0xD4D4D8;
/// the 16 colors of ls, the shell and everybody else
const THEME: [u32; 16] = [
    0x2A2A32, 0xE5534B, 0x57AB5A, 0xD9A441, 0x539BF5, 0xB083F0, 0x39C5CF, 0xC5C8CE, //
    0x6E7681, 0xFF7B72, 0x7EE787, 0xF2CC60, 0x79C0FF, 0xD2A8FF, 0x56D4DD, 0xFFFFFF,
];

/// don't draw more often than this
const FRAME: u64 = 16_000_000;

struct Font {
    width: usize,
    height: usize,
    codes: &'static [u8],
    regular: &'static [u8],
    bold: &'static [u8],
}

impl Font {
    /// for the format see scripts/font.py
    fn parse(file: &'static [u8]) -> Font {
        let (width, height) = (file[8] as usize, file[9] as usize);
        let count = u16::from_le_bytes([file[10], file[11]]) as usize;
        let (codes, glyphs) = file[12..].split_at(count * 2);
        let (regular, bold) = glyphs.split_at(count * width * height / 2);
        Font { width, height, codes, regular, bold }
    }

    fn glyph(&self, ch: char, bold: bool) -> &'static [u8] {
        let code = |i: usize| u16::from_le_bytes([self.codes[2 * i], self.codes[2 * i + 1]]) as u32;
        let (mut low, mut high) = (0, self.codes.len() / 2);
        while low < high {
            let middle = (low + high) / 2;
            if code(middle) < ch as u32 {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        // the last one is the question mark for letters we don't have
        let last = self.codes.len() / 2 - 1;
        let i = if low <= last && code(low) == ch as u32 { low } else { last };
        let size = self.width * self.height / 2;
        &(if bold { self.bold } else { self.regular })[i * size..(i + 1) * size]
    }
}

pub struct Screen {
    pixels: *mut u8,
    pitch: usize,
    size: (usize, usize),
    shifts: [u8; 3],
    font: Font,
    /// how many cells there is room for. the terminal may use less
    room: (usize, usize),
    term: Term,
    /// what each cell looks like right now
    shown: Vec<Option<Cell>>,
    cursor: Option<(usize, usize, Shape)>,
    /// lines scrolled back into the past
    back: usize,
    drawn: u64,
}

static SCREEN: Lock<Option<Screen>> = Lock::new(None);
/// something was written since the last drawing
static CHANGED: AtomicBool = AtomicBool::new(false);
/// shift + page up/down, half screens. the keyboard interrupt can't do it itself
static SCROLL: AtomicIsize = AtomicIsize::new(0);

pub fn init() {
    let Some(fb) = limine::FRAMEBUFFER.get().and_then(|f| f.first()) else { return };
    if fb.bpp != 32 || fb.model != 1 || fb.red_size != 8 {
        println!("screen: {} bits per pixel, can't draw on that", fb.bpp);
        return;
    }
    let size = (fb.width as usize, fb.height as usize);
    let file: &[u8] = if size.0 >= 2400 {
        include_bytes!("../assets/dejavu-16x32.font")
    } else {
        include_bytes!("../assets/dejavu-10x20.font")
    };
    let font = Font::parse(file);
    let room = (size.0 / font.width, size.1 / font.height);
    let mut screen = Screen {
        pixels: fb.address,
        pitch: fb.pitch as usize,
        size,
        shifts: [fb.red_shift, fb.green_shift, fb.blue_shift],
        font,
        room,
        term: Term::new(room.0, room.1),
        shown: vec![None; room.0 * room.1],
        cursor: None,
        back: 0,
        drawn: 0,
    };
    screen.clear();
    // catch up with what was only on the serial line until now
    screen.term.write(crate::log::text().replace('\n', "\r\n").as_bytes());
    screen.draw();
    *SCREEN.lock() = Some(screen);
}

/// cells there is room for, None without a screen
pub fn room() -> Option<(usize, usize)> {
    SCREEN.lock().as_ref().map(|s| s.room)
}

pub fn describe() -> String {
    match &*SCREEN.lock() {
        None => "no screen, serial only\n".into(),
        Some(s) => {
            let (cols, rows) = s.term.size();
            let Font { width, height, .. } = s.font;
            format!("{} x {} pixels, {cols} x {rows} letters of {width} x {height}\n", s.size.0, s.size.1)
        }
    }
}

pub fn resize(cols: usize, rows: usize) {
    if let Some(s) = &mut *SCREEN.lock() {
        let size = (cols.min(s.room.0), rows.min(s.room.1));
        if size != s.term.size() {
            s.term.resize(size.0, size.1);
            s.clear();
            s.draw();
        }
    }
}

pub fn write(bytes: &[u8]) {
    if let Some(s) = &mut *SCREEN.lock() {
        s.back = 0;
        s.term.write(bytes);
        CHANGED.store(true, Relaxed);
        if time::now() - s.drawn > FRAME {
            s.draw();
        }
    }
}

/// from the keyboard interrupt
pub fn scroll_back(up: bool) {
    SCROLL.fetch_add(if up { 1 } else { -1 }, Relaxed);
}

/// draw what write() left for later. called regularly, whenever nothing else is going on
pub fn refresh() {
    let scroll = SCROLL.swap(0, Relaxed);
    if scroll == 0 && !CHANGED.load(Relaxed) {
        return;
    }
    if let Some(s) = &mut *SCREEN.lock() {
        if scroll != 0 {
            let half = s.term.size().1 as isize / 2;
            let back = (s.back as isize + scroll * half).max(0) as usize;
            s.back = back.min(s.term.history().len());
            s.draw();
        } else if time::now() - s.drawn > FRAME {
            s.draw();
        }
    }
}

/// the last words of a panic, even if the lock is taken
pub fn panic(text: &str) {
    if let Some(s) = unsafe { SCREEN.force() } {
        s.back = 0;
        s.term.write(b"\x1b[?1049l\x1b[?25h\x1b[r\x1b[999;1H\r\n\x1b[0;1;97;41m");
        s.term.write(text.replace('\n', "\r\n").as_bytes());
        s.draw();
    }
}

impl Screen {
    fn color(&self, rgb: u32) -> u32 {
        let [r, g, b] = self.shifts;
        (rgb >> 16 & 0xFF) << r | (rgb >> 8 & 0xFF) << g | (rgb & 0xFF) << b
    }

    fn clear(&mut self) {
        let line = vec![self.color(BACKGROUND); self.size.0];
        for y in 0..self.size.1 {
            unsafe {
                line.as_ptr().copy_to_nonoverlapping(self.pixels.add(y * self.pitch) as *mut u32, line.len())
            };
        }
        self.shown.fill(None);
        self.cursor = None;
    }

    fn draw(&mut self) {
        CHANGED.store(false, Relaxed);
        self.term.take_changes();
        let (cols, rows) = self.term.size();
        let cursor = (self.term.cursor_visible && self.back == 0).then(|| {
            let (x, y) = self.term.cursor();
            (x, y, self.term.cursor_shape)
        });
        if cursor != self.cursor {
            for (x, y, _) in [cursor, self.cursor].into_iter().flatten() {
                if let Some(cell) = self.shown.get_mut(y * self.room.0 + x) {
                    *cell = None;
                }
            }
            self.cursor = cursor;
        }
        for y in 0..rows {
            for x in 0..cols {
                let past = self.term.history().len() - self.back + y;
                let cell = match self.term.history().get(past) {
                    Some(line) => line.get(x).copied().unwrap_or(Cell::BLANK),
                    None => self.term.row(y - self.back)[x],
                };
                let at = y * self.room.0 + x;
                if self.shown[at] != Some(cell) {
                    self.shown[at] = Some(cell);
                    let shape = cursor.filter(|c| (c.0, c.1) == (x, y)).map(|c| c.2);
                    self.cell(x, y, cell, shape);
                }
            }
        }
        self.drawn = time::now();
    }

    fn cell(&self, x: usize, y: usize, cell: Cell, cursor: Option<Shape>) {
        let (w, h) = (self.font.width, self.font.height);
        let mut fg = cell.fg.resolve(&THEME, FOREGROUND);
        let mut bg = cell.bg.resolve(&THEME, BACKGROUND);
        if (cell.style & REVERSE != 0) != (cursor == Some(Shape::Block)) {
            (fg, bg) = (bg, fg);
        }
        if cell.style & DIM != 0 {
            fg = mix(bg, fg, 9);
        }
        let shades: [u32; 16] = core::array::from_fn(|ink| self.color(mix(bg, fg, ink as u32)));
        let solid = self.color(fg);
        let glyph = self.font.glyph(cell.ch, cell.style & BOLD != 0);
        let mut line = [0u32; 32];
        for row in 0..h {
            for (pair, packed) in line.chunks_exact_mut(2).zip(&glyph[row * w / 2..(row + 1) * w / 2]) {
                pair[0] = shades[(packed & 15) as usize];
                pair[1] = shades[(packed >> 4) as usize];
            }
            let below = h - row;
            if cell.style & UNDERLINE != 0 && below == h / 10
                || cell.style & STRIKE != 0 && below == h / 2
                || cursor == Some(Shape::Underline) && below <= h / 10
            {
                line.fill(solid);
            }
            if cursor == Some(Shape::Bar) {
                line[..w / 5].fill(solid);
            }
            unsafe {
                let to = self.pixels.add((y * h + row) * self.pitch) as *mut u32;
                line.as_ptr().copy_to_nonoverlapping(to.add(x * w), w);
            }
        }
    }
}

/// 0 gives a, 15 gives b
fn mix(a: u32, b: u32, part: u32) -> u32 {
    let channel = |shift: u32| {
        let (a, b) = (a >> shift & 0xFF, b >> shift & 0xFF);
        ((a * (15 - part) + b * part + 7) / 15) << shift
    };
    channel(16) | channel(8) | channel(0)
}
