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

use dive::diver::{Diver, Wish};
use dive::picture::Picture;
use dive::view::View;
use rt::keys::Code;
use rt::screen::Screen;
use rt::terminal::{size, Keys, Raw};
use rt::*;

rt::main!(main);

/// a key doesn't have to wait longer than this for a portion of work
const PORTION: u64 = 8_000_000;
/// holding down enter makes it as busy as this, but not busier
const PATIENCE: u64 = 200_000_000;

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
    let result = follow(&mut diver, Screen::new(columns, rows));
    print!("\x1b[?1006l\x1b[?1000l\x1b[?25h\x1b[m\x1b[?1049l");
    io::flush();
    result
}

fn follow(diver: &mut Diver, mut screen: Screen) -> Result<(), String> {
    let mut keys = Keys::new(0);
    let mut out = String::new();
    // something has changed that isn't on the screen yet, and it has to be there at once
    let (mut is_old, mut is_urgent) = (true, false);
    let mut next_drawing = 0;
    loop {
        let mut first = None;
        while keys.waiting() || diver.picture().done && !is_old {
            let key = keys.next_key().map_err(|e| e.to_string())?;
            let now = time::uptime();
            if key.code == Code::Enter {
                if now - *first.get_or_insert(now) > PATIENCE {
                    continue;
                }
                diver.picture().sketch(&mut || time::uptime() < now + 4 * PORTION);
            }
            match diver.key(key, now / 1_000_000) {
                Wish::Nothing => {}
                Wish::Draw => (is_old, is_urgent) = (true, true),
                Wish::End => return Ok(()),
            }
            if let Code::Size(columns, rows) = key.code {
                screen = Screen::new(columns as usize, rows as usize);
            }
        }
        let now = time::uptime();
        if is_urgent || is_old && (now >= next_drawing || diver.picture().done) {
            diver.draw(&mut screen);
            screen.show(None, &mut out);
            io::write(out.as_bytes());
            io::flush();
            out.clear();
            (is_old, is_urgent) = (false, false);
            // drawing is work too, and points are more important
            next_drawing = time::uptime() + 40_000_000 + 2 * (time::uptime() - now);
        }
        if !diver.picture().done {
            let end = time::uptime() + PORTION;
            diver.picture().work(&mut || time::uptime() < end && !keys.waiting());
            is_old = true;
        }
    }
}
