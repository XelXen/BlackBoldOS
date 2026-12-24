//! The way of one point, with all its digits, for all others that stay near it: they only
//! have to know how far away they are from it. d -> d * (2 * z + d) + delta, where z is the
//! place of this one and delta the distance they start with.
//!
//! As long as d is tiny, d * d doesn't matter, and then many rounds can be done at once.

use crate::circles::{Circles, Look};
use crate::exact::{Exact, Place, Whole};
use crate::number::{Bound, Wide, F};
use alloc::vec;
use alloc::vec::Vec;

/// 2 * z after some rounds. the loops in assembler know what this looks like
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug)]
pub struct Stop {
    pub x: F,
    pub y: F,
}

/// many rounds at once: d -> a * d + b * delta
#[derive(Clone, Copy)]
pub struct Jump {
    a: Wide,
    b: Wide,
    /// |a| or more
    grow: Bound,
    /// what is missing in the result is less than |a| * bend * all^2, where `all` is
    /// |d| + base
    bend: Bound,
    base: Bound,
    /// for d that aren't larger than this
    reach: Bound,
}

/// a jump that can still become longer
#[derive(Clone, Copy)]
struct Span {
    a: Wide,
    b: Wide,
    grow: Bound,
    /// 1 / grow
    shrink: Bound,
    /// what one delta is worth, in sizes of d at the start: b is less than a * share
    share: Bound,
    bend: Bound,
}

/// a jump takes 2^SMALLEST rounds or more
pub const SMALLEST: u32 = 3;
/// not more than one part in 2^ROUGH is missing after a jump. more jumps don't make it a lot
/// faster, but then there are more points that need all digits
pub const ROUGH: i32 = 40;
/// a path never has more rounds than this
pub const LONGEST: u32 = 1 << 20;

impl Span {
    const NOTHING: Span = Span {
        a: Wide::ONE,
        b: Wide::ZERO,
        grow: Bound::power(0),
        shrink: Bound::power(0),
        share: Bound::ZERO,
        bend: Bound::ZERO,
    };

    /// a single round, from a place where 2 * z is `twice`
    fn new(twice: Wide) -> Span {
        let grow = twice.size();
        let shrink = grow.inverse();
        // d * d is missing. one percent more, because what is missing makes d larger for the
        // rounds that follow
        let mut bend = shrink + shrink.times_power(-6);
        // nobody may be out here without being noticed. everybody with |d| < 2^-31 is still
        // inside, and jumps are only for those that are a lot closer
        if grow.f() >= F(4.0) - F::power(-30) {
            bend = Bound::INFINITE;
        }
        Span { a: twice, b: Wide::ONE, grow, shrink, share: shrink, bend }
    }

    /// first self, then the next one
    fn then(&self, next: &Span) -> Span {
        Span {
            a: next.a * self.a,
            b: next.a * self.b + next.b,
            grow: self.grow * next.grow,
            shrink: self.shrink * next.shrink,
            share: self.share + self.shrink * next.share,
            bend: self.bend + self.grow * next.bend,
        }
    }

    /// for everybody whose delta isn't larger than `largest`
    fn jump(&self, largest: Bound) -> Jump {
        let base = self.share * largest;
        let all = self.bend.inverse().times_power(-ROUGH);
        // |d| may be all - base. taking half is simple, and it costs only one more round
        let reach = if base.times_power(1) < all { all.times_power(-1) } else { Bound::ZERO };
        Jump { a: self.a, b: self.b, grow: self.grow, bend: self.bend, base, reach }
    }
}

impl Jump {
    /// where a point ends up that is `d` away, `size` at most, and how wrong that is
    #[inline(always)]
    pub fn take(&self, d: Wide, wrong: Bound, size: Bound, delta: Wide, rounds: u32) -> (Wide, Bound) {
        let all = size + self.base;
        // every round has added some errors to a and b too, 5 * 2^-53 of them at most. with 8
        // there is also enough room for how wrong the path itself is
        let rounding = Bound::power(rounds.ilog2() as i32 - 50);
        let missing = all * (all * self.bend + rounding);
        (self.a * d + self.b * delta, self.grow * (wrong + missing))
    }
}

pub struct Path {
    exact: Exact,
    /// where the point is, as whole numbers times 2^-e
    pub center: [Whole; 2],
    pub e: usize,
    /// how far away others are at most
    pub largest: Bound,
    /// where it is after 0, 1, 2 ... rounds
    pub stops: Vec<Stop>,
    /// those that are too small for a Stop
    tiny: Vec<(u32, Wide)>,
    /// jumps[level][i] takes 2^(SMALLEST + level) rounds, and there are i of them and one
    /// round before it
    jumps: Vec<Vec<Jump>>,
    /// jumps on every level that wait for a second one, and the one that isn't complete
    waiting: Vec<Span>,
    span: Span,
    /// where it comes close to 0. others on this path look there if they were here before
    pub turns: Vec<u32>,
    circles: Circles,
    /// it goes no further. others that come this far have to start over: every path begins at
    /// 0, so they are as far away from the first stop as they are from 0
    pub done: bool,
}

impl Path {
    /// `bits` is for the bits behind the point
    pub fn new(center: [Whole; 2], e: usize, bits: usize, largest: Bound) -> Path {
        Path {
            exact: Exact::new(&center, e, bits),
            center,
            e,
            largest,
            stops: vec![Stop { x: F::ZERO, y: F::ZERO }],
            tiny: Vec::new(),
            jumps: Vec::new(),
            waiting: Vec::new(),
            span: Span::NOTHING,
            turns: Vec::new(),
            circles: Circles::new(),
            done: false,
        }
    }

    /// how wrong every round is
    pub fn noise(&self) -> Bound {
        self.exact.noise()
    }

    /// how many rounds there are
    pub fn len(&self) -> u32 {
        self.stops.len() as u32 - 1
    }

    /// goes on until there are `goal` rounds
    pub fn extend(&mut self, goal: u32) {
        // |z|^2 here is hardly more than delta. so those that start over at this place don't
        // lose anything, and the path doesn't have to go on
        let close = self.largest.middle(Bound::power(2));
        let goal = goal.min(LONGEST);
        while !self.done && self.len() < goal {
            // most of them are easy. |z| is half of what the others here are about
            let low = close.max(self.circles.low).times_power(-1);
            let most = goal.min(self.circles.next) - (self.len() + 1).min(goal.min(self.circles.next));
            let stops = &mut self.stops;
            let from = stops.len();
            self.exact.run(most, low * low, |[x, y]| stops.push(Stop { x, y }));
            for n in from..self.stops.len() {
                let stop = &self.stops[n];
                self.span = self.span.then(&Span::new(Wide::new(stop.x, stop.y, 0)));
                if n % (1 << SMALLEST) == 0 {
                    self.join();
                }
            }
            let n = self.stops.len() as u32;
            let twice = self.exact.twice();
            let [x, y] = twice.small();
            self.stops.push(Stop { x, y });
            if twice.far < -1 {
                self.tiny.push((n, twice));
            }
            if self.circles.look(n, twice, twice.size()) != Look::Away {
                self.turns.push(n);
            }
            let place = self.exact.round();
            self.done = place != Place::Inside || twice.size() < close || self.len() == LONGEST;
            self.span = self.span.then(&Span::new(twice));
            if n.is_multiple_of(1 << SMALLEST) {
                self.join();
            }
        }
    }

    /// the last few rounds are a jump, and maybe the second half of longer ones
    fn join(&mut self) {
        let mut span = core::mem::replace(&mut self.span, Span::NOTHING);
        for level in 0.. {
            if level == self.jumps.len() {
                self.jumps.push(Vec::new());
                self.waiting.push(Span::NOTHING);
            }
            self.jumps[level].push(span.jump(self.largest));
            if self.jumps[level].len() % 2 == 1 {
                self.waiting[level] = span;
                return;
            }
            span = self.waiting[level].then(&span);
        }
    }

    /// 2 * z after n rounds, however small it is
    #[inline(always)]
    pub fn twice(&self, n: u32) -> Wide {
        let stop = &self.stops[n as usize];
        if stop.x == F::ZERO && stop.y == F::ZERO {
            return match self.tiny.binary_search_by_key(&n, |(m, _)| *m) {
                Ok(i) => self.tiny[i].1,
                Err(_) => Wide::ZERO,
            };
        }
        Wide::new(stop.x, stop.y, 0)
    }

    /// the longest jump from here for somebody who is `size` away, with not more than `most`
    /// rounds. and how many it has
    #[inline(always)]
    pub fn jump(&self, n: u32, size: Bound, most: u32) -> Option<(&Jump, u32)> {
        let n = n.wrapping_sub(1);
        let mut best = None;
        if !n.is_multiple_of(1 << SMALLEST) {
            return None;
        }
        for (level, jumps) in self.jumps.iter().enumerate() {
            let rounds = 1 << (SMALLEST + level as u32);
            match jumps.get((n / rounds) as usize) {
                Some(jump) if n.is_multiple_of(rounds) && size <= jump.reach && rounds <= most => {
                    best = Some((jump, rounds))
                }
                _ => break,
            }
        }
        best
    }
}
