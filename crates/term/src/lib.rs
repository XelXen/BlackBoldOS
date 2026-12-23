//! Terminal emulator without the drawing: bytes go in, a grid of cells comes
//! out. Understands the part of xterm that programs really use, so the same
//! output works on the screen and at the other end of the serial cable.

#![no_std]
extern crate alloc;

mod parser;

use alloc::boxed::Box;
use alloc::collections::VecDeque;
use alloc::vec;
use alloc::vec::Vec;
use parser::{Csi, Event, Parser};

/// lines that scrolled off the top and can be looked at again
const HISTORY: usize = 1000;

/// default, one of the 256 terminal colors, or any rgb value
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Color(u32);

impl Color {
    pub const DEFAULT: Color = Color(0);
    pub fn index(n: u8) -> Color {
        Color(1 << 24 | n as u32)
    }
    pub fn rgb(r: u8, g: u8, b: u8) -> Color {
        Color(2 << 24 | (r as u32) << 16 | (g as u32) << 8 | b as u32)
    }

    /// 0xRRGGBB. the first 16 colors and the default come from the theme
    pub fn resolve(self, theme: &[u32; 16], default: u32) -> u32 {
        let n = self.0 & 0xFF;
        match (self.0 >> 24, n) {
            (0, _) => default,
            (1, 0..=15) => theme[n as usize],
            (1, 16..=231) => {
                let level = |v: u32| if v == 0 { 0 } else { 55 + v * 40 };
                let n = n - 16;
                level(n / 36) << 16 | level(n / 6 % 6) << 8 | level(n % 6)
            }
            (1, _) => (8 + (n - 232) * 10) * 0x010101,
            _ => self.0 & 0xFF_FFFF,
        }
    }
}

pub const BOLD: u8 = 1;
pub const DIM: u8 = 2;
pub const ITALIC: u8 = 4;
pub const UNDERLINE: u8 = 8;
pub const REVERSE: u8 = 16;
pub const STRIKE: u8 = 32;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Cell {
    pub ch: char,
    pub fg: Color,
    pub bg: Color,
    pub style: u8,
}

impl Cell {
    pub const BLANK: Cell = Cell { ch: ' ', fg: Color::DEFAULT, bg: Color::DEFAULT, style: 0 };
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Shape {
    Block,
    Underline,
    Bar,
}

#[derive(Clone, Copy)]
struct Cursor {
    x: usize,
    y: usize,
    /// the last column was just filled, the next letter goes to a new line
    wrap: bool,
    /// colors and style for new text, in a blank cell
    pen: Cell,
}

const HOME: Cursor = Cursor { x: 0, y: 0, wrap: false, pen: Cell::BLANK };

/// a line that leaves the screen at the top
fn remember(history: &mut VecDeque<Box<[Cell]>>, row: &[Cell]) {
    let len = row.iter().rposition(|c| *c != Cell::BLANK).map_or(0, |i| i + 1);
    if history.len() == HISTORY {
        history.pop_front();
    }
    history.push_back(Box::from(&row[..len]));
}

pub struct Term {
    cols: usize,
    rows: usize,
    cells: Vec<Cell>,
    cursor: Cursor,
    saved: Cursor,
    /// first and last line of the part that scrolls
    region: (usize, usize),
    autowrap: bool,
    pub cursor_visible: bool,
    pub cursor_shape: Shape,
    /// the normal screen, while a full-screen program shows the other one
    main: Option<Vec<Cell>>,
    history: VecDeque<Box<[Cell]>>,
    changed: (usize, usize),
    parser: Parser,
}

impl Term {
    pub fn new(cols: usize, rows: usize) -> Term {
        let (cols, rows) = (cols.max(2), rows.max(2));
        Term {
            cols,
            rows,
            cells: vec![Cell::BLANK; cols * rows],
            cursor: HOME,
            saved: HOME,
            region: (0, rows - 1),
            autowrap: true,
            cursor_visible: true,
            cursor_shape: Shape::Block,
            main: None,
            history: VecDeque::new(),
            changed: (0, rows),
            parser: Parser::new(),
        }
    }

    pub fn size(&self) -> (usize, usize) {
        (self.cols, self.rows)
    }

    pub fn cursor(&self) -> (usize, usize) {
        (self.cursor.x, self.cursor.y)
    }

    pub fn row(&self, y: usize) -> &[Cell] {
        &self.cells[y * self.cols..(y + 1) * self.cols]
    }

    /// lines above the screen, the newest one last. they can be shorter than the screen,
    /// or longer if it was wider once
    pub fn history(&self) -> &VecDeque<Box<[Cell]>> {
        &self.history
    }

    /// lines from..to that may look different since the last call
    pub fn take_changes(&mut self) -> (usize, usize) {
        core::mem::replace(&mut self.changed, (self.rows, 0))
    }

    /// new size, what fits stays where it is
    pub fn resize(&mut self, cols: usize, rows: usize) {
        let (cols, rows) = (cols.max(2), rows.max(2));
        // the line with the cursor stays on the screen, so some above it may have to go
        let above = |cursor: &Cursor| (cursor.y + 1).saturating_sub(rows);
        let skip = above(&self.cursor);
        // behind a full-screen program that is a different one. what the program had
        // there is not worth keeping, it draws everything again
        let (normal, saved_skip) = match &self.main {
            Some(main) => (main, above(&self.saved)),
            None => (&self.cells, skip),
        };
        normal.chunks(self.cols).take(saved_skip).for_each(|row| remember(&mut self.history, row));
        let copy = |old: &[Cell], skip: usize| {
            let mut new = vec![Cell::BLANK; cols * rows];
            for (to, from) in new.chunks_mut(cols).zip(old.chunks(self.cols).skip(skip)) {
                let n = to.len().min(from.len());
                to[..n].copy_from_slice(&from[..n]);
            }
            new
        };
        self.main = self.main.as_ref().map(|main| copy(main, saved_skip));
        self.cells = copy(&self.cells, skip);
        (self.cols, self.rows) = (cols, rows);
        for (c, skip) in [(&mut self.cursor, skip), (&mut self.saved, saved_skip)] {
            c.x = c.x.min(cols - 1);
            c.y = c.y.saturating_sub(skip).min(rows - 1);
            c.wrap = false;
        }
        self.region = (0, rows - 1);
        self.changed = (0, rows);
    }

    pub fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            match self.parser.feed(b) {
                Event::Nothing => {}
                Event::Print(ch) => self.print(ch),
                Event::BadThenPrint(ch) => {
                    self.print('\u{FFFD}');
                    self.print(ch);
                }
                Event::BadThenControl(b) => {
                    self.print('\u{FFFD}');
                    self.control(b);
                }
                Event::Control(b) => self.control(b),
                Event::Escape(b) => self.escape(b),
                Event::Csi => {
                    let csi = self.parser.csi;
                    self.csi(&csi);
                }
            }
        }
    }

    // ---- text ----

    fn print(&mut self, ch: char) {
        if matches!(ch, '\u{300}'..='\u{36F}' | '\u{200B}'..='\u{200F}' | '\u{FE00}'..='\u{FE0F}') {
            return; // accents and joiners that belong to the letter before
        }
        if self.cursor.wrap && self.autowrap {
            self.cursor.x = 0;
            self.line_feed();
        }
        let Cursor { x, y, pen, .. } = self.cursor;
        self.cells[y * self.cols + x] = Cell { ch, ..pen };
        self.touch(y, y);
        self.cursor.wrap = x + 1 == self.cols;
        if !self.cursor.wrap {
            self.cursor.x += 1;
        }
    }

    fn control(&mut self, b: u8) {
        match b {
            0x08 => self.go(self.cursor.x.saturating_sub(1), self.cursor.y),
            b'\t' => self.go((self.cursor.x / 8 + 1) * 8, self.cursor.y),
            b'\n' | 0x0B | 0x0C => self.line_feed(),
            b'\r' => self.go(0, self.cursor.y),
            _ => {}
        }
    }

    fn escape(&mut self, b: u8) {
        match b {
            b'7' => self.saved = self.cursor,
            b'8' => self.restore(),
            b'D' => self.line_feed(),
            b'E' => {
                self.go(0, self.cursor.y);
                self.line_feed();
            }
            b'M' => {
                self.cursor.wrap = false;
                if self.cursor.y == self.region.0 {
                    self.scroll_down(self.region.0, 1);
                } else {
                    self.cursor.y = self.cursor.y.saturating_sub(1);
                }
            }
            b'c' => {
                let history = core::mem::take(&mut self.history);
                *self = Term { history, ..Term::new(self.cols, self.rows) };
            }
            _ => {}
        }
    }

    fn line_feed(&mut self) {
        self.cursor.wrap = false;
        if self.cursor.y == self.region.1 {
            self.scroll_up(self.region.0, 1);
        } else if self.cursor.y + 1 < self.rows {
            self.cursor.y += 1;
        }
    }

    // ---- moving things ----

    fn go(&mut self, x: usize, y: usize) {
        self.cursor.x = x.min(self.cols - 1);
        self.cursor.y = y.min(self.rows - 1);
        self.cursor.wrap = false;
    }

    fn restore(&mut self) {
        let c = self.saved;
        self.go(c.x, c.y);
        self.cursor.pen = c.pen;
    }

    fn touch(&mut self, from: usize, to: usize) {
        self.changed = (self.changed.0.min(from), self.changed.1.max(to + 1));
    }

    /// an empty cell in the current background color
    fn blank(&self) -> Cell {
        Cell { bg: self.cursor.pen.bg, ..Cell::BLANK }
    }

    fn fill(&mut self, from: usize, to: usize) {
        let blank = self.blank();
        self.cells[from..to].fill(blank);
        self.touch(from / self.cols, to.saturating_sub(1) / self.cols);
    }

    /// move lines top..=bottom of the region up, the first ones fall out
    fn scroll_up(&mut self, top: usize, n: usize) {
        let (bottom, cols) = (self.region.1, self.cols);
        let n = n.min(bottom + 1 - top);
        if top == 0 && self.main.is_none() {
            self.cells.chunks(cols).take(n).for_each(|row| remember(&mut self.history, row));
        }
        self.cells.copy_within((top + n) * cols..(bottom + 1) * cols, top * cols);
        self.fill((bottom + 1 - n) * cols, (bottom + 1) * cols);
        self.touch(top, bottom);
    }

    fn scroll_down(&mut self, top: usize, n: usize) {
        let (bottom, cols) = (self.region.1, self.cols);
        let n = n.min(bottom + 1 - top);
        self.cells.copy_within(top * cols..(bottom + 1 - n) * cols, (top + n) * cols);
        self.fill(top * cols, (top + n) * cols);
        self.touch(top, bottom);
    }

    // ---- control sequences ----

    fn csi(&mut self, c: &Csi) {
        let Cursor { x, y, .. } = self.cursor;
        let n = c.count(0);
        let line = y * self.cols;
        match (c.private, c.last) {
            (0, b'A') => self.go(
                x,
                if y >= self.region.0 { y.saturating_sub(n).max(self.region.0) } else { y.saturating_sub(n) },
            ),
            (0, b'B' | b'e') => {
                self.go(x, if y <= self.region.1 { (y + n).min(self.region.1) } else { y + n })
            }
            (0, b'C' | b'a') => self.go(x + n, y),
            (0, b'D') => self.go(x.saturating_sub(n), y),
            (0, b'E') => self.go(0, y + n),
            (0, b'F') => self.go(0, y.saturating_sub(n)),
            (0, b'G' | b'`') => self.go(n - 1, y),
            (0, b'd') => self.go(x, n - 1),
            (0, b'H' | b'f') => self.go(c.count(1) - 1, n - 1),
            (0, b'J') => match c.get(0) {
                0 => self.fill(line + x, self.cells.len()),
                1 => self.fill(0, line + x + 1),
                2 => self.fill(0, self.cells.len()),
                3 => self.history.clear(),
                _ => {}
            },
            (0, b'K') => match c.get(0) {
                0 => self.fill(line + x, line + self.cols),
                1 => self.fill(line, line + x + 1),
                2 => self.fill(line, line + self.cols),
                _ => {}
            },
            (0, b'L' | b'M') if y >= self.region.0 && y <= self.region.1 => {
                if c.last == b'L' {
                    self.scroll_down(y, n);
                } else {
                    self.delete_lines(y, n);
                }
                self.go(0, y);
            }
            (0, b'@') => {
                let n = n.min(self.cols - x);
                self.cells.copy_within(line + x..line + self.cols - n, line + x + n);
                self.fill(line + x, line + x + n);
            }
            (0, b'P') => {
                let n = n.min(self.cols - x);
                self.cells.copy_within(line + x + n..line + self.cols, line + x);
                self.fill(line + self.cols - n, line + self.cols);
            }
            (0, b'X') => self.fill(line + x, line + (x + n).min(self.cols)),
            (0, b'S') => self.scroll_up(self.region.0, n),
            (0, b'T') => self.scroll_down(self.region.0, n),
            (0, b'm') => self.style(c),
            (0, b'r') => {
                let top = c.count(0) - 1;
                let bottom = if c.get(1) == 0 { self.rows } else { c.get(1).min(self.rows) };
                if top + 1 < bottom {
                    self.region = (top, bottom - 1);
                    self.go(0, 0);
                }
            }
            (0, b's') => self.saved = self.cursor,
            (0, b'u') => self.restore(),
            (b' ', b'q') => {
                self.cursor_shape = match c.get(0) {
                    3 | 4 => Shape::Underline,
                    5 | 6 => Shape::Bar,
                    _ => Shape::Block,
                }
            }
            (b'?', b'h' | b'l') => {
                for i in 0..c.len {
                    self.mode(c.get(i), c.last == b'h');
                }
            }
            _ => {}
        }
    }

    /// like scroll_up, but the lines are gone for good
    fn delete_lines(&mut self, top: usize, n: usize) {
        let (bottom, cols) = (self.region.1, self.cols);
        let n = n.min(bottom + 1 - top);
        self.cells.copy_within((top + n) * cols..(bottom + 1) * cols, top * cols);
        self.fill((bottom + 1 - n) * cols, (bottom + 1) * cols);
        self.touch(top, bottom);
    }

    fn mode(&mut self, mode: usize, on: bool) {
        match mode {
            7 => self.autowrap = on,
            25 => self.cursor_visible = on,
            1048 if on => self.saved = self.cursor,
            1048 => self.restore(),
            47 | 1047 | 1049 => {
                if on && self.main.is_none() {
                    self.saved = self.cursor;
                    let blank = vec![Cell::BLANK; self.cells.len()];
                    self.main = Some(core::mem::replace(&mut self.cells, blank));
                } else if !on {
                    if let Some(main) = self.main.take() {
                        self.cells = main;
                        self.restore();
                    }
                }
                self.region = (0, self.rows - 1);
                self.touch(0, self.rows - 1);
            }
            _ => {}
        }
    }

    fn style(&mut self, c: &Csi) {
        let pen = &mut self.cursor.pen;
        let mut i = 0;
        while i < c.len.max(1) {
            match c.get(i) {
                0 => *pen = Cell::BLANK,
                1 => pen.style |= BOLD,
                2 => pen.style |= DIM,
                3 => pen.style |= ITALIC,
                4 => pen.style |= UNDERLINE,
                7 => pen.style |= REVERSE,
                9 => pen.style |= STRIKE,
                22 => pen.style &= !(BOLD | DIM),
                23 => pen.style &= !ITALIC,
                24 => pen.style &= !UNDERLINE,
                27 => pen.style &= !REVERSE,
                29 => pen.style &= !STRIKE,
                n @ 30..=37 => pen.fg = Color::index(n as u8 - 30),
                n @ 40..=47 => pen.bg = Color::index(n as u8 - 40),
                n @ 90..=97 => pen.fg = Color::index(n as u8 - 82),
                n @ 100..=107 => pen.bg = Color::index(n as u8 - 92),
                39 => pen.fg = Color::DEFAULT,
                49 => pen.bg = Color::DEFAULT,
                n @ (38 | 48) => {
                    let color = match c.get(i + 1) {
                        5 => {
                            i += 2;
                            Color::index(c.get(i) as u8)
                        }
                        2 => {
                            i += 4;
                            Color::rgb(c.get(i - 2) as u8, c.get(i - 1) as u8, c.get(i) as u8)
                        }
                        _ => return,
                    };
                    if n == 38 {
                        pen.fg = color;
                    } else {
                        pen.bg = color;
                    }
                }
                _ => {}
            }
            i += 1;
        }
    }
}
