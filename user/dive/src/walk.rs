//! How many rounds does a point take until it is out? This only says what is certain: with
//! every point goes a bound for how wrong it can be by now.

use crate::circles::{Circles, Look};
use crate::loops::{self, Pair};
use crate::number::{Bound, Wide, F};
use crate::path::{Path, SMALLEST};
use alloc::vec::Vec;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum End {
    /// |z| >= 2 for the first time after so many rounds
    Out(u32),
    /// it never gets out
    Inside,
    /// not out after as many rounds as it had
    Open,
    /// 53 bits are not enough to say it
    Unsure,
}

/// what a walk needs to go on
#[derive(Clone, Copy, Debug, PartialEq)]
enum Next {
    /// one of the loops
    Plain,
    Near,
    /// nothing
    End(End),
}

/// one point on its way
#[derive(Clone)]
pub struct Walk<'a> {
    pub id: usize,
    /// not more rounds than this
    goal: u32,
    /// rounds until now
    n: u32,
    /// z, or how far away that is from the path
    pub(crate) d: Wide,
    /// d is wrong by this much at most
    pub(crate) wrong: Bound,
    /// a path nearby, if there is one that helps
    path: Option<&'a Path>,
    /// where it is on the path. None if that doesn't matter right now, then d is z
    pub(crate) m: Option<u32>,
    /// how far away the point is from the one of the path
    delta: Wide,
    /// the point itself, as good as 53 bits can say it
    c: [F; 2],
    /// what every round adds to `wrong`, apart from its own rounding
    noise: Bound,
    /// how many rounds the loop may do, and if it stopped before that because of this point
    most: u32,
    stopped: bool,
    circles: Circles,
    /// how many places the path has before this one where it comes close to 0
    turn: usize,
}

impl<'a> Walk<'a> {
    /// from a point `c` that is `delta` away from the one of the path
    pub fn new(id: usize, goal: u32, c: [F; 2], delta: Wide, path: Option<&'a Path>) -> Walk<'a> {
        let (d, noise) = match path {
            Some(path) => (delta, path.noise() + delta.size().times_power(-50)),
            None => (Wide::new(c[0], c[1], 0), Bound::above(loops::PLAIN_NOISE)),
        };
        Walk {
            id,
            goal,
            // the first round is easy
            n: 1,
            m: path.map(|_| 1),
            d,
            wrong: noise,
            path,
            delta,
            c,
            noise,
            most: 0,
            stopped: false,
            circles: Circles::new(),
            turn: 0,
        }
    }

    /// how many rounds it did
    pub fn rounds(&self) -> u32 {
        self.n
    }

    /// does everything that the loops can't do
    fn next(&mut self) -> Next {
        if self.n == 1 && in_big_shapes(self.c) {
            return Next::End(End::Inside);
        }
        loop {
            if self.n >= self.goal {
                return Next::End(End::Open);
            }
            let next = match (self.m, self.path) {
                (Some(m), Some(path)) => self.along(path, m),
                _ => self.alone(),
            };
            if let Some(next) = next {
                return next;
            }
        }
    }

    /// on a path
    fn along(&mut self, path: &'a Path, mut m: u32) -> Option<Next> {
        let mut size = self.d.size() + self.wrong;
        while let Some((jump, rounds)) = path.jump(m, size, self.goal - self.n) {
            (self.d, self.wrong) = jump.take(self.d, self.wrong, size, self.delta, rounds);
            size = self.d.size() + self.wrong;
            self.n += rounds;
            m += rounds;
        }
        self.m = Some(m);
        if self.n == self.goal {
            return None;
        }
        while path.turns.get(self.turn).is_some_and(|turn| *turn < m) {
            self.turn += 1;
        }
        let mut stop = path.len().min(m + (self.goal - self.n));
        if let Some(turn) = path.turns.get(self.turn) {
            if *turn == m {
                self.turn += 1;
                let z = (path.twice(m) + self.d + self.d).half();
                if self.goes_in_circles(z, z.size()) {
                    return Some(Next::End(End::Inside));
                }
            } else {
                stop = stop.min(*turn);
            }
        }
        if stop > m && m > 0 && !self.stopped && self.d.far == 0 && size < Bound::power(loops::NEAR_E - 1) {
            if size < Bound::power(-3 - crate::path::ROUGH) {
                // where the next jump starts
                stop = stop.min(m + (1 << SMALLEST) - (m - 1) % (1 << SMALLEST));
            }
            self.most = stop - m;
            return Some(Next::Near);
        }
        self.stopped = false;
        self.round(path, m)
    }

    /// a single round, for whatever is too difficult for the others
    #[inline(never)]
    fn round(&mut self, path: &'a Path, mut m: u32) -> Option<Next> {
        let twice = path.twice(m);
        let mut sum = twice + self.d;
        let z = (sum + self.d).half();
        let mut size = self.d.size();
        let z_size = z.size();
        if let Some(end) = self.is_out(z_size) {
            return Some(Next::End(end));
        }
        if z_size < size
            || m == path.len()
            || (size >= Bound::power(loops::NEAR_E - 1) && z_size >= Bound::power(loops::RESTART_E))
        {
            // the path is no help any more
            self.wrong = self.wrong + (twice.size() + size).times_power(-51);
            self.d = z;
            if z_size >= Bound::power(loops::RESTART_E) {
                self.m = None;
                return None;
            }
            // but close to 0 it starts over
            if m == path.len() {
                self.circles.hurry(self.n);
            }
            self.m = Some(0);
            self.turn = 0;
            if self.goes_in_circles(z, z_size) {
                return Some(Next::End(End::Inside));
            }
            (m, sum, size) = (0, z, z_size);
        }
        // d * s + delta
        let twice_z = sum.size() + size;
        self.wrong = self.wrong * (twice_z + self.wrong) + (size * twice_z).times_power(-50) + self.noise;
        self.d = self.d * sum + self.delta;
        self.n += 1;
        self.m = Some(m + 1);
        None
    }

    /// without a path
    fn alone(&mut self) -> Option<Next> {
        self.circles.start_over(self.n);
        if self.stopped {
            self.stopped = false;
            let size = self.d.size();
            if let Some(end) = self.is_out(size) {
                return Some(Next::End(end));
            }
            if self.goes_in_circles(self.d, size) {
                return Some(Next::End(End::Inside));
            }
            if self.path.is_some() && size < Bound::power(loops::RESTART_E) {
                self.m = Some(0);
                self.turn = 0;
                return None;
            }
            if size + self.wrong < Bound::above(F(1.75)) {
                return Some(self.plain());
            }
            // one round by hand
            let [x, y] = [self.d.x, self.d.y];
            let xy = x * y;
            self.d = Wide::new(x * x - y * y + self.c[0], xy + xy + self.c[1], 0);
            self.wrong = self.wrong * (size + self.wrong).times_power(1) + Bound::above(loops::PLAIN_NOISE);
            self.n += 1;
            return None;
        }
        Some(self.plain())
    }

    fn plain(&mut self) -> Next {
        self.most = self.goal.min(self.circles.next) - self.n;
        Next::Plain
    }

    /// if it is `size` away from 0
    fn is_out(&self, size: Bound) -> Option<End> {
        let (size, wrong) = (size.f(), self.wrong.f());
        // rounding is much less than this
        let tiny = F::power(-26);
        if size + wrong < F(2.0) - tiny {
            None
        } else if size - wrong >= F(2.0) + tiny {
            Some(End::Out(self.n))
        } else {
            Some(End::Unsure)
        }
    }

    /// it is at z now, `size` away from 0. was it here before, and does it have to come back
    /// again and again?
    #[inline(never)]
    fn goes_in_circles(&mut self, z: Wide, size: Bound) -> bool {
        // z can be 0
        let size = size + self.wrong;
        let Look::Back(rounds, moved) = self.circles.look(self.n, z, size) else { return false };
        self.returns(z, rounds, moved.middle(size) + self.wrong.times_power(2))
    }

    /// does everything that is closer than `radius` come even closer after so many rounds?
    /// then it stays there forever
    fn returns(&self, z: Wide, rounds: u32, radius: Bound) -> bool {
        if self.wrong > radius {
            return false;
        }
        let mut other = self.clone();
        other.wrong = radius;
        other.goal = self.n + rounds;
        other.circles = Circles::never();
        if other.run() != End::Open {
            return false;
        }
        let mut end = other.d;
        if let (Some(m), Some(path)) = (other.m, self.path) {
            end = (path.twice(m) + end + end).half();
        }
        // `wrong` is rounded too, by less than this
        let tiny = radius.times_power(-26);
        let moved = (end - z).size() + (end.size() + z.size()).times_power(-50);
        moved + other.wrong + tiny <= radius
    }

    /// without company
    pub fn run(&mut self) -> End {
        loop {
            match self.next() {
                Next::End(end) => return end,
                next => run_loop(next, &mut [self]),
            }
        }
    }

    /// i is the place in the pair
    fn load(&self, pair: &mut Pair, i: usize) {
        let near = self.m.is_some();
        let [x, y] = if near { self.delta.small() } else { self.c };
        let mut noise = if near { self.noise.f() } else { loops::PLAIN_NOISE };
        if near && self.delta.far < -1 {
            noise = noise + self.delta.size().f(); // it became 0
        }
        let low = self.circles.low.f();
        let low = low * low;
        let start_over = F::power(2 * loops::RESTART_E);
        pair.x[i] = self.d.x;
        pair.y[i] = self.d.y;
        pair.wrong[i] = self.wrong.f();
        pair.add_x[i] = x;
        pair.add_y[i] = y;
        pair.noise[i] = noise;
        pair.low[i] = if self.path.is_some() && low < start_over { start_over } else { low };
    }

    fn store(&mut self, pair: &Pair, i: usize, rounds: u32, stopped: bool) {
        self.d = Wide::new(pair.x[i], pair.y[i], 0);
        self.wrong = Bound::above(pair.wrong[i]);
        self.n += rounds;
        self.m = self.m.map(|m| m + rounds);
        self.stopped = stopped;
    }
}

/// is it in one of the two big shapes? all of that stays inside, and there are formulas for them:
/// a cardioid around 0, and a circle around -1
pub fn in_big_shapes([x, y]: [F; 2]) -> bool {
    // more than what rounding can do
    let tiny = F::power(-46);
    let yy = y * y;
    let (a, b) = (x - F(0.25), x + F(1.0));
    let q = a * a + yy;
    q * (q + a) + tiny < yy * F(0.25) || b * b + yy + tiny < F(0.0625)
}

/// for one walk, or for two that need the same loop
fn run_loop(next: Next, walks: &mut [&mut Walk]) {
    let last = walks.len() - 1;
    let mut pair: Pair = loops::EMPTY;
    for i in 0..2 {
        walks[i.min(last)].load(&mut pair, i);
    }
    let rounds = walks[0].most.min(walks[last].most);
    let (done, fine) = if next == Next::Plain {
        loops::plain(&mut pair, rounds)
    } else {
        let stops = [0, last].map(|i| {
            let m = walks[i].m.unwrap_or(0) as usize;
            walks[i].path.map_or(&[][..], |path| &path.stops[m..m + rounds as usize])
        });
        loops::near(&mut pair, stops)
    };
    for (i, walk) in walks.iter_mut().enumerate() {
        walk.store(&pair, i, done, fine >> i & 1 == 0);
    }
}

/// lets all of them walk, two at a time, because that takes hardly longer than one
pub fn run<'a>(mut more: impl FnMut() -> Option<Walk<'a>>, mut end: impl FnMut(&Walk, End)) {
    let mut walks: Vec<Walk> = Vec::with_capacity(4);
    // those that wait for company, one for each loop
    let mut waiting: [Option<usize>; 2] = [None; 2];
    let mut ready: Vec<usize> = Vec::with_capacity(4);
    let mut free: Vec<usize> = Vec::with_capacity(4);
    loop {
        let i = match ready.pop() {
            Some(i) => i,
            None => match (more(), free.pop()) {
                (Some(walk), Some(i)) => {
                    walks[i] = walk;
                    i
                }
                (Some(walk), None) => {
                    walks.push(walk);
                    walks.len() - 1
                }
                (None, _) => break,
            },
        };
        let next = walks[i].next();
        match next {
            Next::End(result) => {
                end(&walks[i], result);
                free.push(i);
            }
            _ => {
                let place = &mut waiting[(next == Next::Near) as usize];
                let Some(other) = place.take() else {
                    *place = Some(i);
                    continue;
                };
                if let Ok([a, b]) = walks.get_disjoint_mut([i, other]) {
                    run_loop(next, &mut [a, b]);
                }
                ready.extend([other, i]);
            }
        }
    }
    for i in waiting.into_iter().flatten() {
        let result = walks[i].run();
        end(&walks[i], result);
    }
}
