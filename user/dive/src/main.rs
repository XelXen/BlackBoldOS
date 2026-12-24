//! dive [place]: dive into the Mandelbrot set
//!
//!   dive            starts with all of it
//!   dive 1423       starts in the lower right quarter of the upper left one, and so on
//!
//! z               choose a quarter of the picture, with the arrows
//! enter           zoom into it. hold it down to fall
//! esc             or don't
//! tab             go back out
//! ctrl-c          end
//!
//! A click chooses a quarter too, and a second one zooms in, if the terminal knows the mouse.
//!
//! Every point has the color of the exact result, no matter how deep it is. First there is
//! a rough picture, and it gets better while you look at it. Black points don't get out:
//! it tries as many rounds as a place needs to say that, but not more than a million.
//!
//!   dive --print 1423 99 58
//!
//! prints a place with 99 x 58 points as numbers. The first line has x and y of the upper
//! left point, the distance to the next one and an exponent e, the first three times 2^-e.
//! The second line has the most rounds of z * z + c that it tried. Then there is one line
//! for every row with the number of rounds until |z| >= 2, or that limit if it is still less.

#![no_std]
#![no_main]

use dive::diver::Diver;
use dive::follow::{follow, World};
use dive::picture::Picture;
use dive::view::View;
use rt::keys::Key;
use rt::screen::Screen;
use rt::terminal::{size, Keys, Raw};
use rt::*;

rt::main!(main);

/// 1 and 2 are the upper quarters, 3 and 4 the lower ones
fn way(text: &str) -> Result<Vec<[bool; 2]>, String> {
    let quarter = |c: char| match c {
        '1'..='4' => Ok([c == '2' || c == '4', c >= '3']),
        _ => Err(format!("a place looks like 1423, not {text}")),
    };
    text.chars().map(quarter).collect()
}

fn main() -> Result<(), String> {
    let args = args();
    match args[1..] {
        [] => dive(&[]),
        ["--print", place, columns, rows] => {
            let number = |text: &str| match text.parse() {
                Ok(n @ 1..=10000) => Ok(n),
                _ => Err(format!("{text} points?")),
            };
            print(&way(place)?, number(columns)?, number(rows)?);
            Ok(())
        }
        [place] => dive(&way(place)?),
        _ => Err("usage: dive [place]".into()),
    }
}

fn print(way: &[[bool; 2]], columns: usize, rows: usize) {
    let view = way.iter().fold(View::first(columns, rows), |view, quarter| view.quarter(*quarter));
    let mut picture = Picture::new(view);
    picture.work(&mut || true);
    let view = &picture.view;
    println!("{} {} {} {}\n{}", view.x, view.y, view.space, view.e, picture.limit);
    let mut line = String::new();
    for (i, rounds) in picture.rounds().enumerate() {
        line += &format!("{rounds}");
        if (i + 1) % columns == 0 {
            println!("{line}");
            line.clear();
        } else {
            line.push(' ');
        }
    }
}

fn dive(way: &[[bool; 2]]) -> Result<(), String> {
    if !(fs::File { fd: 0 }).is_terminal() || !(fs::File { fd: 1 }).is_terminal() {
        return Err("this needs the screen, but there is also: dive --print".into());
    }
    let (columns, rows) = size();
    let mut diver = Diver::new(columns, rows, way);
    let _raw = Raw::new();
    print!("\x1b[?1049h\x1b[?25l\x1b[?1000h\x1b[?1006h");
    let result = follow(&mut diver, Screen::new(columns, rows), &mut Terminal(Keys::new(0)));
    print!("\x1b[?1006l\x1b[?1000l\x1b[?25h\x1b[m\x1b[?1049l");
    io::flush();
    result
}

struct Terminal(Keys);

impl World for Terminal {
    fn waiting(&mut self) -> bool {
        self.0.waiting()
    }

    fn key(&mut self) -> Result<Key, String> {
        self.0.next_key().map_err(|e| e.to_string())
    }

    fn now(&mut self) -> u64 {
        time::uptime()
    }

    fn show(&mut self, out: &str) {
        io::write(out.as_bytes());
        io::flush();
    }
}
