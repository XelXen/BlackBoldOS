//! Where the dive is, what the keys do with it, and what that looks like

use crate::colors::Colors;
use crate::picture::{Picture, UNKNOWN};
use crate::view::View;
use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use rt::keys::{Code, Key};
use rt::screen::{Color, Screen, Style};

pub struct Diver {
    /// how many points fit on the screen. a letter is two points high
    columns: usize,
    rows: usize,
    /// the whole way from the first view to this one, that is never empty
    steps: Vec<Step>,
    /// is somebody choosing a quarter? if not, all of them look the same
    is_choosing: bool,
    /// until then another enter goes on without choosing, in ms
    falling: u64,
}

struct Step {
    view: View,
    /// None if it has to be calculated again
    picture: Option<Picture>,
    /// None as long as nothing is known about this place
    colors: Option<Colors>,
    /// the chosen quarter, or the one that is chosen first: right, down
    quarter: [bool; 2],
    /// nobody has chosen that one or seen it on a picture, so there can still be a better one
    is_guess: bool,
}

/// a key that is held down comes again after less than this
const HELD: u64 = 1000;
/// so many pictures stay in memory, that makes the way back short
const KEPT: usize = 16;

/// what the program has to do after a key
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Wish {
    Nothing,
    Draw,
    End,
}

impl Diver {
    /// starts with everything, and goes into these quarters from there
    pub fn new(columns: usize, rows: usize, way: &[[bool; 2]]) -> Diver {
        let rows = 2 * rows;
        let view = View::first(columns, rows);
        let (colors, quarter) = (Some(Colors::FIRST), [false; 2]);
        let first = Step { view, picture: None, colors, quarter, is_guess: false };
        let mut diver = Diver { columns, rows, steps: vec![first], is_choosing: false, falling: 0 };
        for quarter in way {
            let step = diver.step();
            (step.quarter, step.is_guess) = (*quarter, false);
            let view = step.view.quarter(*quarter);
            diver.steps.push(Step { view, picture: None, colors: None, quarter: *quarter, is_guess: true });
        }
        diver
    }

    fn step(&mut self) -> &mut Step {
        let last = self.steps.len() - 1;
        &mut self.steps[last]
    }

    /// how many quarters away from the first view is this?
    pub fn depth(&self) -> usize {
        self.steps.len() - 1
    }

    /// what is on the screen now
    pub fn picture(&mut self) -> &mut Picture {
        let (columns, rows, is_first) = (self.columns, self.rows, self.depth() == 0);
        let fits = |view: &View| (view.columns, view.rows) == (columns, rows);
        let step = self.step();
        let picture = match step.picture.take() {
            Some(picture) if fits(&picture.view) => picture,
            old => {
                let view = match () {
                    _ if fits(&step.view) => step.view.clone(),
                    _ if is_first => View::first(columns, rows),
                    _ => step.view.fitted(columns, rows),
                };
                let mut picture = match old {
                    Some(old) => old.fitted(view),
                    None => Picture::new(view),
                };
                picture.put_first(step.quarter);
                picture
            }
        };
        step.picture.insert(picture)
    }

    /// `now` is in ms, since whenever
    pub fn key(&mut self, key: Key, now: u64) -> Wish {
        if key.ctrl().is_some_and(|c| c == 'c' || c == 'q') {
            return Wish::End;
        }
        // a wheel can arrive as ctrl with up or down
        if key.ctrl || key.alt {
            return Wish::Nothing;
        }
        self.suggest();
        let [right, down] = self.step().quarter;
        match key.code {
            Code::Char('z' | 'Z') => {
                self.is_choosing = !self.is_choosing;
                Wish::Draw
            }
            Code::Escape if self.is_choosing => {
                self.is_choosing = false;
                Wish::Draw
            }
            Code::Left if self.is_choosing => self.choose([false, down]),
            Code::Right if self.is_choosing => self.choose([true, down]),
            Code::Up if self.is_choosing => self.choose([right, false]),
            Code::Down if self.is_choosing => self.choose([right, true]),
            Code::Enter if self.is_choosing || now < self.falling => {
                self.falling = now + HELD;
                self.go_in()
            }
            Code::Tab | Code::Backspace if self.depth() > 0 => {
                (self.is_choosing, self.falling) = (false, 0);
                self.steps.pop();
                Wish::Draw
            }
            Code::Click(column, row) => {
                let there = [2 * column as usize >= self.columns, 4 * row as usize >= self.rows];
                if self.is_choosing && there == [right, down] {
                    return self.go_in();
                }
                self.is_choosing = true;
                self.choose(there)
            }
            Code::Size(columns, rows) => {
                (self.columns, self.rows) = (columns as usize, 2 * rows as usize);
                Wish::Draw
            }
            _ => Wish::Nothing,
        }
    }

    fn choose(&mut self, quarter: [bool; 2]) -> Wish {
        let step = self.step();
        (step.quarter, step.is_guess) = (quarter, false);
        self.picture().put_first(quarter);
        Wish::Draw
    }

    /// where the dive starts nobody has chosen a quarter, so it's the one with the most to see.
    /// the later that is decided the more is known, but what somebody has seen has to stay
    fn suggest(&mut self) {
        if self.is_choosing && self.step().is_guess && self.picture().is_rough() {
            let quarter = self.picture().busiest().unwrap_or(self.step().quarter);
            self.choose(quarter);
        }
    }

    fn go_in(&mut self) -> Wish {
        self.is_choosing = false;
        self.step().is_guess = false;
        let Step { quarter, colors, .. } = *self.step();
        let mut picture = self.picture().quarter(quarter);
        let colors = Colors::new(picture.numbers()).or(colors);
        // somebody who holds enter down should fall to where there is something to see
        let next = picture.busiest().unwrap_or(quarter);
        picture.put_first(next);
        let view = picture.view.clone();
        self.steps.push(Step { view, picture: Some(picture), colors, quarter: next, is_guess: false });
        if let Some(old) = self.depth().checked_sub(KEPT) {
            self.steps[old].picture = None;
        }
        Wish::Draw
    }

    pub fn draw(&mut self, screen: &mut Screen) {
        self.suggest();
        let label = self.label();
        let (quarter, is_choosing) = (self.step().quarter, self.is_choosing);
        let picture = self.picture();
        let numbers = if picture.is_rough() { picture.numbers() } else { Vec::new() };
        let step = self.step();
        // once it has colors it keeps them, everything else would flicker
        step.colors = step.colors.or_else(|| Colors::new(numbers));
        let colors = step.colors.unwrap_or(Colors::FIRST);
        let picture = self.picture();
        let [columns, rows] = [picture.view.columns, picture.view.rows];
        for y in 0..rows / 2 {
            for x in 0..columns {
                let [upper, lower] = [2 * y, 2 * y + 1].map(|row| {
                    let color = match picture.shown(x, row) {
                        UNKNOWN => [0; 3],
                        rounds if rounds == picture.limit => [0; 3],
                        rounds => colors.of(rounds),
                    };
                    let is_chosen = [2 * x >= columns, 2 * row >= rows] == quarter;
                    let [r, g, b] = if is_choosing && !is_chosen { behind_veil(color) } else { color };
                    Color::Mix(r, g, b)
                });
                let ch = if upper == lower { ' ' } else { '▀' };
                screen.set(x, y, ch, Style { fg: Some(upper), bg: Some(lower), flags: 0 });
            }
        }
        screen.text(0, rows / 2 - 1, &label, Style::color(7).on(0));
    }

    fn label(&self) -> String {
        let place = match self.depth() {
            0 => String::new(),
            depth => format!(" {depth}: {} times closer ", power(depth)),
        };
        let [long, short] = match self.depth() {
            _ if self.is_choosing => {
                [" arrows: choose  enter: zoom in  esc: never mind ", " arrows, enter, esc "]
            }
            0 => [" z: zoom in  ctrl-c: end ", " z  ctrl-c "],
            1 | 2 => [" z: zoom in  tab: back out  ctrl-c: end ", " z  tab  ctrl-c "],
            _ => ["", ""],
        };
        // what fits. somebody who has to choose wants to know how
        match self.columns {
            columns if place.len() + long.len() <= columns => place + long,
            columns if place.len() + short.len() <= columns => place + short,
            _ if self.is_choosing => short.into(),
            _ => place,
        }
    }
}

/// all quarters but the chosen one look like this. black isn't black there, because a view can
/// be black everywhere
fn behind_veil(color: [u8; 3]) -> [u8; 3] {
    const VEIL: [u8; 3] = [30, 32, 40];
    [0, 1, 2].map(|i| (color[i] as u32 * 108 / 256) as u8 + VEIL[i])
}

/// 2^steps, short enough to read
fn power(steps: usize) -> String {
    let (mut n, mut zeros) = (1u64, 0);
    for _ in 0..steps {
        n *= 2;
        if n >= 1 << 60 {
            (n, zeros) = (n / 10, zeros + 1);
        }
    }
    let digits = format!("{n}");
    match digits.len() + zeros {
        ..7 => digits,
        len => format!("{}.{}e{}", &digits[..1], &digits[1..2], len - 1),
    }
}
