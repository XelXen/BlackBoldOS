//! Which color a number of rounds has

use alloc::vec::Vec;

/// from dark blue over white to orange, and around again
const STOPS: [[u32; 3]; 5] = [[0, 7, 100], [32, 107, 203], [237, 255, 255], [255, 170, 0], [90, 20, 30]];
/// from one of them to the next one
const ONE: u32 = 1 << 10;
/// the lowest number has this place between them
const START: u32 = 3 * ONE / 8;
/// if the numbers of a view don't differ more than this, its colors don't have to either
const LEAST: u32 = 12;

/// Every view has its own ones. Deep down, points next to each other can be hundreds of rounds
/// apart, and with the same colors everywhere that would look like noise. So the lowest number
/// of a view is dark blue, half of them are less than two stops away from that, and from there
/// on it takes twice as many rounds to come two stops further.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Colors {
    low: u32,
    /// half of the numbers are less than this above the lowest one
    middle: u32,
}

impl Colors {
    /// for the view that shows everything
    pub const FIRST: Colors = Colors { low: 1, middle: LEAST };

    /// for a view with these numbers. None if there aren't any
    pub fn new(mut rounds: Vec<u32>) -> Option<Colors> {
        let low = *rounds.iter().min()?;
        let half = rounds.len() / 2;
        let middle = *rounds.select_nth_unstable(half).1 - low;
        Some(Colors { low, middle: middle.max(LEAST) })
    }

    /// red, green, blue
    pub fn of(&self, rounds: u32) -> [u8; 3] {
        let above = (rounds.saturating_sub(self.low) as u64) << 32;
        let place = START + 2 * log2(above / self.middle as u64 + (1 << 32));
        let (stop, part) = ((place / ONE) as usize, place % ONE);
        let (from, to) = (STOPS[stop % STOPS.len()], STOPS[(stop + 1) % STOPS.len()]);
        [0, 1, 2].map(|i| ((from[i] * (ONE - part) + to[i] * part) / ONE) as u8)
    }
}

/// log2(n / 2^32) in parts of 1 / ONE. n isn't less than 2^32
fn log2(n: u64) -> u32 {
    let mut log = n.ilog2() - 32;
    // from 2^31 to 2^32
    let mut rest = n >> (log + 1);
    for _ in 0..ONE.ilog2() {
        // a square has twice the logarithm
        rest = (rest * rest) >> 31;
        let more = rest >> 32;
        rest >>= more;
        log = 2 * log + more as u32;
    }
    log
}
