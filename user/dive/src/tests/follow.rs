//! The real loop, on a computer that only exists in here: every look at its clock takes a while,
//! and the keys come when they should

use super::keys::{keys_of, Window, DOWN, LEFT, RIGHT, UP};
use super::{way_to, Random};
use crate::diver::Diver;
use crate::follow::{follow, World};
use rt::keys::{Code, Key};
use rt::screen::Screen;
use std::collections::VecDeque;
use std::string::String;
use std::vec::Vec;
use std::{format, vec};
use term::{Color, Term};

struct Computer {
    /// in µs, like the others
    now: u64,
    /// what a look at the clock takes, together with the work before it
    look: u64,
    /// what it takes to show something
    show: u64,
    /// those that nobody has taken yet, and when they come
    keys: VecDeque<(u64, Key)>,
    term: Term,
    /// when something new was on the screen, and the label
    shown: Vec<(u64, String)>,
}

/// `look` and `show`
const QUICK: [u64; 2] = [10, 500];
const SLOW: [u64; 2] = [1000, 5000];
const VERY_SLOW: [u64; 2] = [5000, 60_000];

/// what a button on a page sends, if there is a terminal on it: whatever was going on, zoom in
const BUTTON: &str = "\x1b\x1b[<0;1;1mz\r";

impl World for Computer {
    fn waiting(&mut self) -> bool {
        self.keys.front().is_some_and(|(time, _)| *time <= self.now)
    }

    fn key(&mut self) -> Result<Key, String> {
        let (time, key) = self.keys.pop_front().ok_or("the last key has to end it")?;
        self.now = self.now.max(time);
        if let Code::Size(columns, rows) = key.code {
            self.term = Term::new(columns as usize, rows as usize);
        }
        Ok(key)
    }

    fn now(&mut self) -> u64 {
        self.now += self.look;
        self.now * 1000
    }

    fn show(&mut self, out: &str) {
        self.now += self.show;
        self.term.write(out.as_bytes());
        if !out.is_empty() {
            self.shown.push((self.now, label(&self.term)));
        }
    }
}

/// all these keys, at these times in ms, and then ctrl-c
fn play(
    [columns, rows]: [usize; 2],
    way: &[[bool; 2]],
    [look, show]: [u64; 2],
    keys: &[(u64, &str)],
    end: u64,
) -> Computer {
    let keys = keys.iter().copied().chain([(end, "\x03")]);
    let keys = keys.flat_map(|(time, text)| keys_of(text).into_iter().map(move |key| (time * 1000, key)));
    let term = Term::new(columns, rows);
    let mut computer = Computer { now: 0, look, show, keys: keys.collect(), term, shown: vec![] };
    let mut diver = Diver::new(columns, rows, way);
    follow(&mut diver, Screen::new(columns, rows), &mut computer).unwrap();
    assert!(computer.keys.is_empty());
    computer
}

/// a space has a color too, but nobody can see it
fn seen(term: &Term) -> Vec<(char, Option<Color>, Color)> {
    let rows = (0..term.size().1).flat_map(|y| term.row(y));
    rows.map(|cell| (cell.ch, (cell.ch != ' ').then_some(cell.fg), cell.bg)).collect()
}

fn label(term: &Term) -> String {
    let last = term.row(term.size().1 - 1);
    last.iter().map(|cell| cell.ch).filter(|ch| *ch != '▀').collect()
}

#[test]
fn it_gets_better_until_it_is_complete() {
    let computer = play([100, 30], &[], SLOW, &[], 60_000);
    assert!(seen(&computer.term) == seen(&Window::new(100, 30, &[]).finish().term));
    assert!(computer.shown.len() > 3, "{:?}", computer.shown);
}

#[test]
fn every_key_is_answered_at_once() {
    // it is still busy with all of these
    let zoom = format!("z{RIGHT}\r");
    let keys = [(50, "z"), (90, RIGHT), (130, "\r"), (220, "\t"), (290, &zoom), (400, "z"), (500, "\x1b")];
    let computer = play([80, 25], &[], SLOW, &keys, 600);
    let times: Vec<u64> = computer.shown.iter().map(|(time, _)| *time).collect();
    for (time, key) in keys {
        // not one that was on its way already
        let next = times.iter().find(|shown| **shown - SLOW[1] > time * 1000).unwrap();
        assert!(*next < (time + 25) * 1000, "{key:?} at {time}: {times:?}");
    }
}

#[test]
fn nothing_piles_up() {
    // somebody holds down enter or that button for three seconds, 30 of them come in a second
    for held in ["\r", BUTTON] {
        let mut keys = vec![(1000, "z\r")];
        keys.extend((1..90).map(|i| (1000 + 33 * i, held)));
        let computer = play([60, 21], &way_to([60, 42], -0.7453, 0.1127, 6), VERY_SLOW, &keys, 4000);
        // it goes on all the time, but it ends when they let go
        let times: Vec<u64> =
            computer.shown.iter().map(|(time, _)| *time).filter(|time| *time > 1_000_000).collect();
        assert!(times.windows(2).all(|pair| pair[1] - pair[0] < 500_000), "{held:?}: {times:?}");
        assert!(computer.now < 4_350_000, "{held:?}: {}", computer.now);
        // and it either goes in or it doesn't, but nobody has to choose
        let labels: Vec<&String> = computer.shown.iter().map(|(_, label)| label).collect();
        assert!(!labels.iter().any(|label| label.contains("arrows")), "{held:?}: {labels:?}");
        let depth: usize = labels[labels.len() - 1].split(':').next().unwrap().trim().parse().unwrap();
        assert!((40..90).contains(&depth), "{held:?}: {depth}");
    }
}

#[test]
fn an_enter_for_nothing() {
    // the next one has to work, whenever it comes
    for pause in [0, 10, 150, 250, 900, 5000] {
        let keys = [(1000, "\r"), (1000 + pause, "z\r")];
        let computer = play([40, 12], &[], QUICK, &keys, 9000);
        assert!(label(&computer.term).starts_with(" 1: 2 times closer "), "z and enter {pause} ms later");
    }
}

#[test]
fn nothing_gets_lost() {
    let click = "\x1b[<0;25;4M\x1b[<0;25;4m";
    let (low, high) = ("\x1b[8;9;30t", "\x1b[8;12;40t");
    let some = ["\r", "\r", "z", "z\r", BUTTON, UP, DOWN, LEFT, RIGHT, "\t", "\x1b", click, low, high];
    let mut random = Random(5);
    for _ in 0..60 {
        let mut time = 0;
        let mut keys: Vec<(u64, String)> = vec![];
        for _ in 0..12 {
            // enough to finish the picture, and never close to the second in which it still falls
            time += [300, 300, 1200][random.below(3)];
            keys.push((time, (0..=random.below(3)).map(|_| some[random.below(some.len())]).collect()));
        }
        let keys: Vec<(u64, &str)> = keys.iter().map(|(time, text)| (*time, text.as_str())).collect();
        let computer = play([40, 12], &[], QUICK, &keys, time + 1000);
        // the same without any hurry
        let mut window = Window::new(40, 12, &[]);
        for (time, text) in &keys {
            window.finish().now = *time;
            window.keys(text);
        }
        window.finish();
        let labels = [&computer.term, &window.term].map(label);
        assert!(seen(&computer.term) == seen(&window.term), "{labels:?} after {keys:?}");
    }
}
