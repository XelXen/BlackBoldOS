//! Finding text

use crate::text::{pos, Pos, Text};
use alloc::vec::Vec;

pub struct Search {
    what: Vec<char>,
    /// "a" finds a and A, "A" only A
    exact: bool,
}

fn fold(c: char) -> char {
    if c.is_ascii() {
        c.to_ascii_lowercase()
    } else {
        c.to_lowercase().next().unwrap_or(c)
    }
}

impl Search {
    pub fn new(what: &str) -> Search {
        Search { what: what.chars().collect(), exact: what.chars().any(char::is_uppercase) }
    }

    pub fn len(&self) -> usize {
        self.what.len()
    }

    fn fits(&self, letters: &[char]) -> bool {
        let same = |(a, b): (&char, &char)| a == b || !self.exact && fold(*a) == *b;
        letters.len() >= self.what.len() && letters.iter().zip(&self.what).all(same)
    }

    pub fn in_line(&self, line: &[char], from: usize) -> Option<usize> {
        if self.what.is_empty() {
            return None;
        }
        (from..line.len()).find(|&i| self.fits(&line[i..]))
    }

    /// the first one from here on, or from the top if there are no more
    pub fn next(&self, text: &Text, from: Pos) -> Option<Pos> {
        let count = text.lines().len();
        (0..=count).find_map(|i| {
            let line = (from.line + i) % count;
            let start = if i == 0 { from.column } else { 0 };
            self.in_line(text.line(line), start).map(|column| pos(line, column))
        })
    }

    /// the last one that starts before this
    pub fn previous(&self, text: &Text, before: Pos) -> Option<Pos> {
        let count = text.lines().len();
        (0..=count).find_map(|i| {
            let line = (before.line + count - i) % count;
            let end = if i == 0 { before.column } else { usize::MAX };
            let all = self.all_in_line(text.line(line)).take_while(|column| *column < end);
            all.last().map(|column| pos(line, column))
        })
    }

    pub fn all_in_line<'a>(&'a self, line: &'a [char]) -> impl Iterator<Item = usize> + 'a {
        let mut from = 0;
        core::iter::from_fn(move || {
            let found = self.in_line(line, from)?;
            from = found + self.what.len();
            Some(found)
        })
    }

    /// how many there are, and how many of them start before this
    pub fn count(&self, text: &Text, before: Pos) -> (usize, usize) {
        let (mut all, mut first) = (0, 0);
        for (i, line) in text.lines().iter().enumerate() {
            for column in self.all_in_line(line) {
                all += 1;
                first += (pos(i, column) < before) as usize;
            }
        }
        (all, first)
    }
}
