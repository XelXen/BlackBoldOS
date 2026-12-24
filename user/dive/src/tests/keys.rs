//! Keys go in like from a terminal, and what comes out has to look right in the terminal of
//! the kernel

use super::{way_to, Random};
use crate::colors::Colors;
use crate::diver::{Diver, Wish};
use rt::keys::{parse, Code, Key};
use rt::screen::Screen;
use std::string::String;
use std::vec::Vec;
use std::{format, vec};
use term::{Color, Term};

pub struct Window {
    diver: Diver,
    screen: Screen,
    pub term: Term,
    /// in ms
    pub now: u64,
}

pub const UP: &str = "\x1b[A";
pub const DOWN: &str = "\x1b[B";
pub const RIGHT: &str = "\x1b[C";
pub const LEFT: &str = "\x1b[D";
const ENTER: &str = "\r";
const TAB: &str = "\t";
const ESCAPE: &str = "\x1b";
const CHOOSING: &str = " arrows: choose  enter: zoom in  esc: never mind ";

/// without those that nobody gets
pub fn keys_of(text: &str) -> Vec<Key> {
    let mut bytes = text.as_bytes();
    let mut keys = vec![];
    while !bytes.is_empty() {
        let (key, len) = parse(bytes).unwrap_or((Key::new(Code::Escape), 1));
        bytes = &bytes[len..];
        keys.push(key);
    }
    keys.retain(|key| key.code != Code::Unknown);
    keys
}

impl Window {
    pub fn new(columns: usize, rows: usize, way: &[[bool; 2]]) -> Window {
        let (screen, term) = (Screen::new(columns, rows), Term::new(columns, rows));
        let mut window = Window { diver: Diver::new(columns, rows, way), screen, term, now: 5000 };
        window.draw();
        window
    }

    /// all of these come at once. says what the last one was good for
    pub fn keys(&mut self, input: &str) -> Wish {
        let mut wish = Wish::Nothing;
        for key in keys_of(input) {
            if key.code == Code::Enter {
                self.diver.picture().sketch(&mut || true);
            }
            wish = self.diver.key(key, self.now);
            if let Code::Size(columns, rows) = key.code {
                let (columns, rows) = (columns as usize, rows as usize);
                (self.screen, self.term) = (Screen::new(columns, rows), Term::new(columns, rows));
            }
        }
        self.draw();
        wish
    }

    /// calculates until nothing is missing
    pub fn finish(&mut self) -> &mut Window {
        self.diver.picture().work(&mut || true);
        self.draw();
        self
    }

    /// only until there is something everywhere
    fn start(&mut self) -> &mut Window {
        while !self.diver.picture().is_rough() {
            let mut looks = 0..2;
            self.diver.picture().work(&mut || looks.next().is_some());
        }
        self.draw();
        self
    }

    /// the quarter with the most to see, if there is one
    fn busiest(&mut self) -> Option<usize> {
        self.diver.picture().busiest().map(|[right, down]| down as usize * 2 + right as usize)
    }

    fn draw(&mut self) {
        let mut out = String::new();
        self.diver.draw(&mut self.screen);
        self.screen.show(None, &mut out);
        self.term.write(out.as_bytes());
    }

    fn label(&self) -> String {
        let last = self.term.row(self.term.size().1 - 1);
        last.iter().take_while(|cell| cell.bg == Color::index(0)).map(|cell| cell.ch).collect()
    }

    /// the colors of all points, row by row, without those in the line of the label
    fn points(&self) -> Vec<Vec<Color>> {
        let rows = (0..self.term.size().1 - 1).map(|y| self.term.row(y));
        rows.flat_map(|row| {
            let upper = row.iter().map(|cell| match cell.ch {
                '▀' => cell.fg,
                ' ' => cell.bg,
                ch => panic!("what does {ch} do here?"),
            });
            [upper.collect(), row.iter().map(|cell| cell.bg).collect()]
        })
        .collect()
    }

    /// which quarters look like in `before`? the others have to look different everywhere
    fn bright(&self, before: &[Vec<Color>]) -> Vec<usize> {
        let (columns, rows) = (self.term.size().0, 2 * self.term.size().1);
        let mut same = [0; 4];
        let mut all = [0; 4];
        for (y, (row, old)) in self.points().iter().zip(before).enumerate() {
            for (x, (color, old)) in row.iter().zip(old).enumerate() {
                let quarter = (2 * y >= rows) as usize * 2 + (2 * x >= columns) as usize;
                same[quarter] += (color == old) as usize;
                all[quarter] += 1;
            }
        }
        assert!((0..4).all(|i| same[i] == 0 || same[i] == all[i]), "{same:?} of {all:?}");
        (0..4).filter(|i| same[*i] > 0).collect()
    }

    /// the quarter that is chosen as soon as the selector is there
    fn chosen(&mut self) -> usize {
        self.keys(ESCAPE);
        let everything = self.points();
        self.keys("z");
        let bright = self.bright(&everything);
        assert_eq!(bright.len(), 1);
        bright[0]
    }
}

/// all places with one, two or three digits
fn places() -> Vec<Vec<[bool; 2]>> {
    let mut all = vec![vec![]];
    for i in 0..1 + 4 + 16 {
        for n in 0..4 {
            all.push([&all[i][..], &[[n % 2 == 1, n >= 2]]].concat());
        }
    }
    all.split_off(1)
}

#[test]
fn z_brings_up_the_selector() {
    let mut window = Window::new(60, 21, &[]);
    let everything = window.finish().points();
    assert_eq!(window.label(), " z: zoom in  ctrl-c: end ");
    // nothing is chosen, so there is nothing to do for these
    for keys in [UP, DOWN, LEFT, RIGHT, ENTER, TAB, "\x1b\x1b", "x"] {
        assert_eq!(window.keys(keys), Wish::Nothing, "{keys:?}");
    }
    assert_eq!((window.points(), window.diver.depth()), (everything.clone(), 0));
    window.keys("z");
    assert_eq!(window.label(), CHOOSING);
    for (keys, quarter) in [("", 0), (LEFT, 0), (RIGHT, 1), (DOWN, 3), (RIGHT, 3), (LEFT, 2), (UP, 0)] {
        window.keys(keys);
        assert_eq!(window.bright(&everything), [quarter], "after {keys:?}");
    }
    // never mind, in two ways
    for keys in [ESCAPE, "z"] {
        window.keys(keys);
        assert_eq!(window.points(), everything);
        window.keys("z");
    }
    window.keys(&format!("{RIGHT}{DOWN}{ENTER}"));
    assert_eq!(window.diver.depth(), 1);
    assert_eq!(window.label(), " 1: 2 times closer  z: zoom in  tab: back out  ctrl-c: end ");
    // that is bright again, and something is there right away
    let new = window.points();
    assert!(new.iter().flatten().any(|color| *color != Color::rgb(0, 0, 0)));
    window.keys("z");
    assert_eq!(window.bright(&new).len(), 1);
}

#[test]
fn everything_has_its_color() {
    let mut window = Window::new(41, 13, &[]);
    let points = window.finish().points();
    let picture = window.diver.picture();
    for (y, row) in points.iter().enumerate() {
        for (x, color) in row.iter().enumerate() {
            let rounds = picture.shown(x, y);
            let [r, g, b] = if rounds == picture.limit { [0; 3] } else { Colors::FIRST.of(rounds) };
            assert_eq!(*color, Color::rgb(r, g, b), "{x} {y}");
        }
    }
}

#[test]
fn enter_falls_as_long_as_it_is_held() {
    let mut window = Window::new(40, 12, &way_to([40, 24], -0.7453, 0.1127, 6));
    window.keys("z");
    for depth in 7..30 {
        window.keys(ENTER);
        assert_eq!(window.diver.depth(), depth);
        window.now += 33;
    }
    // it goes where something is to see
    let colors = window.finish().points().concat();
    assert!(colors.iter().filter(|color| **color != colors[0]).count() > 100);
    window.now += 900;
    window.keys(ENTER);
    assert_eq!(window.diver.depth(), 30);
    // that was somebody else
    window.now += 1100;
    assert_eq!(window.keys(ENTER), Wish::Nothing);
    window.keys("z\r");
    assert_eq!(window.diver.depth(), 31);
    // tab ends it at once
    window.keys("\t\r");
    assert_eq!(window.diver.depth(), 30);
}

#[test]
fn it_starts_where_something_is_to_see() {
    let mut count = 0;
    for way in places() {
        let mut window = Window::new(81, 31, &way);
        // some of them are blue or black everywhere
        let Some(quarter) = window.start().finish().busiest() else { continue };
        assert_eq!(window.chosen(), quarter, "{way:?}");
        for _ in 0..12 {
            window.keys(ENTER);
            window.now += 33;
        }
        let colors = window.finish().points().concat();
        assert!(colors.iter().any(|color| *color != colors[0]), "{way:?} ends in one color");
        // somebody can bring up the selector before anything is known, too
        let mut window = Window::new(81, 31, &way);
        window.keys("z");
        assert_eq!(window.finish().chosen(), quarter, "{way:?}");
        count += 1;
    }
    assert!(count > 40);
}

#[test]
fn a_choice_stays() {
    // everything that is to see here is on the left
    let way = [[true, false], [true, true]];
    let click = "\x1b[<0;50;3M\x1b[<0;50;3m";
    for (keys, quarter) in [("", 0), (UP, 1), (DOWN, 3), (RIGHT, 3), (LEFT, 2), (click, 1)] {
        let mut window = Window::new(60, 21, &way);
        window.keys(&format!("z{keys}"));
        window.finish();
        assert_eq!((window.chosen(), window.chosen()), (quarter, quarter), "{keys:?}");
    }
    // and nothing moves while somebody looks at it, even if more is known in the end
    let mut others = 0;
    for way in places() {
        let mut window = Window::new(81, 31, &way);
        let quarter = window.start().chosen();
        assert_eq!(window.finish().chosen(), quarter, "{way:?}");
        others += window.busiest().is_some_and(|busiest| busiest != quarter) as usize;
    }
    assert!(others > 0);
}

#[test]
fn clicks() {
    let mut window = Window::new(60, 21, &[]);
    let everything = window.finish().points();
    let click = |column: usize, row: usize| format!("\x1b[<0;{column};{row}M\x1b[<0;{column};{row}m");
    // the first letter of the right half is the 31st, and the 11th line belongs to both
    for (column, row, quarter) in [(1, 21, 2), (30, 11, 0), (31, 12, 3), (60, 1, 1), (31, 11, 1)] {
        window.keys(ESCAPE);
        window.keys(&click(column, row));
        assert_eq!((window.bright(&everything), window.diver.depth()), (vec![quarter], 0));
    }
    // the wheel and the other buttons
    window.keys("\x1b[<64;50;5M\x1b[<65;50;5M\x1b[<2;50;5M\x1b[<1;50;5M\x1b[<32;50;5M");
    assert_eq!((window.bright(&everything), window.diver.depth()), (vec![1], 0));
    window.keys(&click(45, 3));
    assert_eq!((window.diver.depth(), window.label().contains("choose")), (1, false));
    window.keys(&click(45, 3));
    window.keys(&click(5, 3));
    assert_eq!(
        (window.diver.depth(), window.label().as_str()),
        (1, " 1: 2 times closer  arrows, enter, esc ")
    );
    window.keys(&click(1, 1));
    assert_eq!(window.diver.depth(), 2);
}

#[test]
fn the_page_can_scroll() {
    let mut window = Window::new(60, 21, &[]);
    window.keys("z");
    for keys in ["\x1b[1;5A", "\x1b[1;5B\x1b[1;5B\x1b[1;5B", "\x1b[1;3C", "\x1bz"] {
        assert_eq!(window.keys(keys), Wish::Nothing, "{keys:?}");
    }
    assert_eq!(window.label(), CHOOSING);
}

#[test]
fn the_way_back() {
    let mut window = Window::new(30, 9, &way_to([30, 18], -0.7453, 0.1127, 3));
    let mut views = vec![window.finish().points()];
    window.keys("z");
    // more than it can remember
    for _ in 0..20 {
        window.keys(ENTER);
        views.push(window.finish().points());
    }
    for keys in [TAB, "\x7f"].iter().cycle().take(20) {
        views.pop();
        assert_eq!(window.keys(keys), Wish::Draw);
        assert_eq!(Some(&window.finish().points()), views.last());
    }
    window.keys("\t\t\t");
    assert_eq!((window.diver.depth(), window.keys(TAB)), (0, Wish::Nothing));
    window.finish();
    assert_eq!(window.points(), Window::new(30, 9, &[]).finish().points());
}

#[test]
fn it_remembers_where_it_went() {
    let way = [[true, false], [true, true]];
    // with a choice, with what it suggests, and before it knows anything about the place
    for (keys, quarter) in [("z\x1b[A\r", 1), ("z\r", 0), ("", 3)] {
        let mut window = Window::new(60, 21, &way);
        if keys.is_empty() {
            for code in [Code::Char('z'), Code::Enter] {
                window.diver.key(Key::new(code), 0);
            }
        }
        window.keys(keys);
        assert_eq!(window.diver.depth(), 3);
        for before in [quarter, 3, 1] {
            window.keys(TAB);
            assert_eq!(window.finish().chosen(), before, "{keys:?} at {}", window.diver.depth());
        }
    }
}

#[test]
fn a_new_size() {
    let mut window = Window::new(60, 20, &way_to([60, 40], -0.7453, 0.1127, 5));
    window.finish();
    window.keys(&format!("z{RIGHT}"));
    let old = window.points();
    window.keys("\x1b[8;9;30t");
    // still the same place, half as large, and nobody has to wait for it
    let black = |color: &Color| [Color::rgb(0, 0, 0), Color::rgb(30, 32, 40)].contains(color);
    let quarters = |points: &[Vec<Color>]| {
        let mut count = [0; 4];
        for (y, row) in points.iter().enumerate() {
            for (x, color) in row.iter().enumerate() {
                count[y * 2 / points.len() * 2 + x * 2 / row.len()] += black(color) as usize;
            }
        }
        count.map(|n| n * 100 / (points.len() * points[0].len()))
    };
    let (old_count, count) = (quarters(&old), quarters(&window.points()));
    assert!((0..4).all(|i| old_count[i].abs_diff(count[i]) < 5), "{old_count:?} {count:?}");
    assert_eq!(window.label(), " arrows, enter, esc ");
    window.finish();
    let half = window.points();
    window.keys(ESCAPE);
    assert_eq!(window.bright(&half), [1]);
    window.keys("\x1b[8;20;60tz");
    assert_eq!(window.finish().points(), old);
    window.keys(ENTER);
    assert_eq!(window.diver.depth(), 6);
    // the first view has the same place in every size
    let mut window = Window::new(33, 9, &[]);
    window.keys("\x1b[8;30;100t\x1b[8;20;61t");
    assert_eq!(window.finish().points(), Window::new(61, 20, &[]).finish().points());
}

#[test]
fn the_end() {
    for before in ["", "z", "z\r", "z\r\t"] {
        for end in ["\x03", "\x11"] {
            assert_eq!(Window::new(30, 9, &[]).keys(&format!("{before}{end}")), Wish::End);
        }
    }
}

#[test]
fn how_close_it_is() {
    for (depth, columns, label) in [
        (1, 80, " 1: 2 times closer  z: zoom in  tab: back out  ctrl-c: end "),
        (2, 50, " 2: 4 times closer  z  tab  ctrl-c "),
        (2, 30, " 2: 4 times closer "),
        (19, 80, " 19: 524288 times closer "),
        (20, 80, " 20: 1.0e6 times closer "),
        (100, 80, " 100: 1.2e30 times closer "),
        (1000, 80, " 1000: 1.0e301 times closer "),
    ] {
        assert_eq!(Window::new(columns, 9, &vec![[true, false]; depth]).label(), label);
    }
}

#[test]
fn colors_go_by_the_logarithm() {
    let stops = [[0, 7, 100], [32, 107, 203], [237, 255, 255], [255, 170, 0], [90, 20, 30]];
    let mut random = Random(7);
    assert_eq!(Colors::new(vec![]), None);
    for _ in 0..200 {
        let (low, far) = (1 + random.below(1 << 19) as u32, 1 + random.below(1 << 19));
        let mut rounds: Vec<u32> = (0..201).map(|_| low + random.below(far) as u32).collect();
        let colors = Colors::new(rounds.clone()).unwrap();
        rounds.sort();
        let middle = (rounds[100] - rounds[0]).max(12);
        for n in rounds.iter().copied() {
            let place = 0.375 + 2.0 * (1.0 + (n - rounds[0]) as f64 / middle as f64).log2();
            let (stop, part) = (place as usize, place.fract());
            let (from, to) = (stops[stop % 5], stops[(stop + 1) % 5]);
            for (i, color) in colors.of(n).into_iter().enumerate() {
                let right = from[i] as f64 * (1.0 - part) + to[i] as f64 * part;
                assert!((color as f64 - right).abs() < 2.0, "{n} in {colors:?}");
            }
        }
    }
}
