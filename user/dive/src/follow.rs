//! The loop that everything goes through: it takes keys, shows pictures, and works on them in
//! between

use crate::diver::{Diver, Wish};
use alloc::string::String;
use rt::keys::{Code, Key};
use rt::screen::Screen;

/// where the keys come from, where the pictures go, and what time it is. main.rs has the real
/// one, the tests have their own
pub trait World {
    /// is there a key already?
    fn waiting(&mut self) -> bool;
    /// the next one, however long that takes
    fn key(&mut self) -> Result<Key, String>;
    /// in ns, since whenever
    fn now(&mut self) -> u64;
    fn show(&mut self, out: &str);
}

/// a key doesn't have to wait longer than this for a portion of work
const PORTION: u64 = 8_000_000;
/// while somebody holds down enter the screen can be this late, but not later
const PATIENCE: u64 = 200_000_000;

/// until somebody wants to end it
pub fn follow(diver: &mut Diver, mut screen: Screen, world: &mut dyn World) -> Result<(), String> {
    let mut out = String::new();
    // something has changed that isn't on the screen yet
    let mut is_old = true;
    // and if that was a key: since when. somebody is waiting for it
    let mut due = None;
    let mut next_drawing = 0;
    loop {
        while world.waiting() || diver.picture().done && !is_old {
            let mut key = world.key()?;
            let now = world.now();
            if key.code == Code::Enter {
                if due.is_some_and(|due| now - due > PATIENCE) {
                    // not this one. then the z before it doesn't count either
                    key = Key::new(Code::Escape);
                } else {
                    diver.picture().sketch(&mut || world.now() < now + 4 * PORTION);
                }
            }
            match diver.key(key, now / 1_000_000) {
                Wish::Nothing => {}
                Wish::Draw => (is_old, due) = (true, due.or(Some(now))),
                Wish::End => return Ok(()),
            }
            if let Code::Size(columns, rows) = key.code {
                screen = Screen::new(columns as usize, rows as usize);
            }
        }
        let now = world.now();
        if due.is_some() || is_old && (now >= next_drawing || diver.picture().done) {
            diver.draw(&mut screen);
            screen.show(None, &mut out);
            world.show(&out);
            out.clear();
            (is_old, due) = (false, None);
            // drawing is work too, and points are more important
            next_drawing = world.now() + 40_000_000 + 2 * (world.now() - now);
        }
        if !diver.picture().done {
            let end = world.now() + PORTION;
            diver.picture().work(&mut || world.now() < end && !world.waiting());
            is_old = true;
        }
    }
}
