//! Was it here before? A point that stays inside comes back to the same few places in the end.
//! The best place to notice that is the one that is closest to 0.

use crate::number::{Bound, Wide};

/// looking for it starts over again and again, because in the beginning a point can be anywhere
#[derive(Clone)]
pub struct Circles {
    /// start over after so many rounds
    pub next: u32,
    /// only what is closer to 0 is interesting
    pub low: Bound,
    /// the closest one so far, and when that was
    at: Wide,
    n: u32,
}

/// what a place is good for
#[derive(PartialEq)]
pub enum Look {
    /// nothing
    Away,
    /// the closest one until now
    Closest,
    /// it was here before, so many rounds ago and so far away
    Back(u32, Bound),
}

/// most points are out before that
const FIRST: u32 = 512;

impl Circles {
    pub fn new() -> Circles {
        Circles { next: FIRST, low: Bound::ZERO, at: Wide::ZERO, n: 0 }
    }

    pub fn never() -> Circles {
        Circles { next: u32::MAX, ..Circles::new() }
    }

    /// there is a reason to look for it now
    pub fn hurry(&mut self, n: u32) {
        if self.next == FIRST {
            self.next = n;
        }
    }

    pub fn start_over(&mut self, n: u32) {
        if n >= self.next {
            *self = Circles { next: n + n, low: Bound::INFINITE, at: Wide::ZERO, n: 0 };
        }
    }

    /// after n rounds it is at z, `size` away from 0
    pub fn look(&mut self, n: u32, z: Wide, size: Bound) -> Look {
        self.start_over(n);
        if size > self.low || self.low == Bound::ZERO {
            return Look::Away;
        }
        let moved = (z - self.at).size();
        if self.n != 0 && moved.times_power(3) < size {
            // one is enough for now
            self.low = Bound::ZERO;
            return Look::Back(n - self.n, moved);
        }
        (self.at, self.n) = (z, n);
        // something that is a bit further away can be the same place
        self.low = size + size.times_power(-6);
        Look::Closest
    }
}
