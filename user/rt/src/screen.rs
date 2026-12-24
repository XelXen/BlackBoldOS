//! For programs that use the whole screen. They draw all of it into this again and
//! again, and only what is really different goes to the terminal. That matters at
//! the end of a slow line.

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::fmt::Write;

pub const BOLD: u8 = 1;
pub const DIM: u8 = 2;
pub const UNDERLINE: u8 = 4;
pub const REVERSE: u8 = 8;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Color {
    /// one of the 256 that every terminal has
    Number(u8),
    /// red, green, blue
    Mix(u8, u8, u8),
}

/// None is the usual color
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub struct Style {
    pub fg: Option<Color>,
    pub bg: Option<Color>,
    pub flags: u8,
}

impl Style {
    pub const PLAIN: Style = Style { fg: None, bg: None, flags: 0 };

    pub const fn color(fg: u8) -> Style {
        Style { fg: Some(Color::Number(fg)), ..Style::PLAIN }
    }

    pub const fn on(self, bg: u8) -> Style {
        Style { bg: Some(Color::Number(bg)), ..self }
    }

    pub const fn with(self, flags: u8) -> Style {
        Style { flags: self.flags | flags, ..self }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Cell {
    pub ch: char,
    pub style: Style,
}

const BLANK: Cell = Cell { ch: ' ', style: Style::PLAIN };

pub struct Screen {
    columns: usize,
    rows: usize,
    cells: Vec<Cell>,
    /// what the terminal shows. None: could be anything
    shown: Option<Vec<Cell>>,
    /// where the next letter would go, if we know
    at: Option<(usize, usize)>,
    pen: Style,
    cursor_visible: Option<bool>,
}

impl Screen {
    pub fn new(columns: usize, rows: usize) -> Screen {
        Screen {
            columns,
            rows,
            cells: vec![BLANK; columns * rows],
            shown: None,
            at: None,
            pen: Style::PLAIN,
            cursor_visible: None,
        }
    }

    pub fn size(&self) -> (usize, usize) {
        (self.columns, self.rows)
    }

    pub fn cell(&self, x: usize, y: usize) -> Cell {
        self.cells[y * self.columns + x]
    }

    /// start a new picture
    pub fn clear(&mut self) {
        self.cells.fill(BLANK);
    }

    /// what doesn't fit on the screen is ignored
    pub fn set(&mut self, x: usize, y: usize, ch: char, style: Style) {
        if x >= self.columns || y >= self.rows {
            return;
        }
        // these would do something else than taking up one cell
        let hidden = ch.is_control()
            || matches!(ch, '\u{300}'..='\u{36F}' | '\u{200B}'..='\u{200F}' | '\u{FE00}'..='\u{FE0F}');
        let ch = if hidden { char::REPLACEMENT_CHARACTER } else { ch };
        // nobody can see the color of nothing
        let style = match ch {
            ' ' if style.flags & (UNDERLINE | REVERSE) == 0 => Style { bg: style.bg, ..Style::PLAIN },
            _ => style,
        };
        self.cells[y * self.columns + x] = Cell { ch, style };
    }

    /// gives the column behind the text
    pub fn text(&mut self, x: usize, y: usize, text: &str, style: Style) -> usize {
        let mut x = x;
        for ch in text.chars() {
            self.set(x, y, ch, style);
            x += 1;
        }
        x
    }

    /// something else has written to the terminal, so send everything next time
    pub fn forget(&mut self) {
        self.shown = None;
    }

    /// what the terminal needs to look like this
    pub fn show(&mut self, cursor: Option<(usize, usize)>, out: &mut String) {
        let mut shown = match self.shown.take() {
            Some(shown) => shown,
            None => {
                out.push_str("\x1b[m\x1b[H\x1b[2J");
                (self.at, self.pen, self.cursor_visible) = (Some((0, 0)), Style::PLAIN, None);
                vec![BLANK; self.cells.len()]
            }
        };
        self.scroll(&mut shown, out);
        for y in 0..self.rows {
            let row = y * self.columns..(y + 1) * self.columns;
            self.row(y, &shown[row], out);
        }
        shown.copy_from_slice(&self.cells);
        self.shown = Some(shown);
        if let Some((x, y)) = cursor {
            self.go(x.min(self.columns - 1), y.min(self.rows - 1), out);
        }
        if self.cursor_visible != Some(cursor.is_some()) {
            out.push_str(if cursor.is_some() { "\x1b[?25h" } else { "\x1b[?25l" });
            self.cursor_visible = Some(cursor.is_some());
        }
    }

    fn row(&mut self, y: usize, shown: &[Cell], out: &mut String) {
        let row = y * self.columns;
        // the end of most rows is empty, there is a short way to say that
        let last = self.cells[row + self.columns - 1];
        let empty = last.ch == ' ' && last.style.flags == 0;
        let used = self.cells[row..row + self.columns].iter().rposition(|c| *c != last).map_or(0, |i| i + 1);
        for (x, shown) in shown.iter().enumerate() {
            let cell = self.cells[row + x];
            if cell == *shown {
                continue;
            }
            // repeating one or two letters is shorter than jumping over them
            if let Some((from, line)) = self.at {
                if line == y && from < x && x - from <= 3 {
                    let between = row + from..row + x;
                    if self.cells[between.clone()].iter().all(|c| c.style == self.pen) {
                        between.for_each(|i| self.put(self.cells[i], out));
                    }
                }
            }
            self.go(x, y, out);
            if empty && x >= used && self.columns - x > 3 {
                self.set_pen(cell.style, out);
                out.push_str("\x1b[K");
                return;
            }
            self.put(cell, out);
        }
    }

    fn put(&mut self, cell: Cell, out: &mut String) {
        let mut style = cell.style;
        if cell.ch == ' ' && style.fg.is_none() && style.flags == self.pen.flags {
            style.fg = self.pen.fg; // makes no difference here, and the next letter may need it
        }
        self.set_pen(style, out);
        out.push(cell.ch);
        // some terminals use two cells for these. and after the last column they
        // don't agree either
        let sure = (cell.ch as u32) < 0x1100;
        self.at = self.at.map(|(x, y)| (x + 1, y)).filter(|(x, _)| *x < self.columns && sure);
    }

    fn go(&mut self, x: usize, y: usize, out: &mut String) {
        let _ = match self.at {
            Some(at) if at == (x, y) => Ok(()),
            Some((_, line)) if line == y => write!(out, "\x1b[{}G", x + 1),
            _ => write!(out, "\x1b[{};{}H", y + 1, x + 1),
        };
        self.at = Some((x, y));
    }

    fn set_pen(&mut self, style: Style, out: &mut String) {
        if self.pen == style {
            return;
        }
        let mut old = core::mem::replace(&mut self.pen, style);
        let mut codes = Codes { out, next: "\x1b[" };
        // there is only one way to switch something off: all of it. no number means that
        let is_less = |old: Option<Color>, new: Option<Color>| old.is_some() && new.is_none();
        if old.flags & !style.flags != 0 || is_less(old.fg, style.fg) || is_less(old.bg, style.bg) {
            codes.add(&[]);
            old = Style::PLAIN;
        }
        for (flag, code) in [(BOLD, 1), (DIM, 2), (UNDERLINE, 4), (REVERSE, 7)] {
            if style.flags & !old.flags & flag != 0 {
                codes.add(&[code]);
            }
        }
        for (color, old, first) in [(style.fg, old.fg, 30), (style.bg, old.bg, 40)] {
            match color {
                None => {}
                _ if color == old => {}
                Some(Color::Number(n @ 0..=7)) => codes.add(&[first + n]),
                Some(Color::Number(n @ 8..=15)) => codes.add(&[first + 52 + n]),
                Some(Color::Number(n)) => codes.add(&[first + 8, 5, n]),
                Some(Color::Mix(r, g, b)) => codes.add(&[first + 8, 2, r, g, b]),
            }
        }
        out.push('m');
    }

    /// if most of the picture only moved up or down, then let the terminal move it.
    /// `shown` is what it shows after that, so a bad guess costs time and nothing else
    fn scroll(&mut self, shown: &mut [Cell], out: &mut String) {
        let new: Vec<u64> = self.cells.chunks(self.columns).map(hash).collect();
        let old: Vec<u64> = shown.chunks(self.columns).map(hash).collect();
        if new.iter().zip(&old).filter(|(new, old)| new != old).count() < 4 {
            return;
        }
        let (mut most, mut best) = (2, None);
        for by in 1..self.rows {
            for up in [true, false] {
                let (to, from) = if up { (&new[..], &old[by..]) } else { (&new[by..], &old[..]) };
                let moved = |i: usize| to[i] == from[i];
                let mut lines = (0..self.rows - by).filter(|&i| moved(i) && new[i] != old[i]);
                let Some(first) = lines.next() else { continue };
                let last = lines.next_back().unwrap_or(first);
                let right = (first..=last).filter(|&i| moved(i)).count();
                let lost = (first..=last + by).filter(|&y| new[y] == old[y]).count();
                if right > lost + most {
                    (most, best) = (right - lost, Some((first, last + by, by, up)));
                }
            }
        }
        let Some((first, last, by, up)) = best else { return };
        self.set_pen(Style::PLAIN, out); // new lines get the color of the pen
        let _ = write!(out, "\x1b[{};{}r\x1b[{by}{}\x1b[r", first + 1, last + 1, if up { 'S' } else { 'T' });
        self.at = None;
        let region = &mut shown[first * self.columns..(last + 1) * self.columns];
        let (kept, moved) = (region.len() - by * self.columns, by * self.columns);
        if up {
            region.copy_within(moved.., 0);
            region[kept..].fill(BLANK);
        } else {
            region.copy_within(..kept, moved);
            region[..moved].fill(BLANK);
        }
    }
}

/// the numbers of an escape sequence. a picture can have thousands of them, so this is fast
struct Codes<'a> {
    out: &'a mut String,
    /// what comes before the next number
    next: &'static str,
}

impl Codes<'_> {
    fn add(&mut self, codes: &[u8]) {
        if codes.is_empty() {
            self.out.push_str(self.next);
            self.next = ";";
        }
        for code in codes {
            self.out.push_str(self.next);
            self.next = ";";
            for (unit, smallest) in [(100, 100), (10, 10), (1, 0)] {
                if *code >= smallest {
                    self.out.push((b'0' + code / unit % 10) as char);
                }
            }
        }
    }
}

fn hash(row: &[Cell]) -> u64 {
    row.iter().fold(0xCBF2_9CE4_8422_2325, |hash, cell| {
        let color = |c: Option<Color>| match c {
            None => 1 << 25,
            Some(Color::Number(n)) => 1 << 24 | n as u64,
            Some(Color::Mix(r, g, b)) => u32::from_be_bytes([0, r, g, b]) as u64,
        };
        let parts = [
            cell.ch as u64 | (cell.style.flags as u64) << 32,
            color(cell.style.fg) << 32 | color(cell.style.bg),
        ];
        parts.iter().fold(hash, |hash, part| (hash ^ part).wrapping_mul(0x100_0000_01B3).rotate_left(29))
    })
}
