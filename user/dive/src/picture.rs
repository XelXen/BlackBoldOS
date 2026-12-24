//! All points of a view: what is known about them already, and what to find out next.
//!
//! It starts with a few points that are far away from each other, and with every pass the
//! space between them gets half as wide. Then come those that 53 bits can't decide. All of
//! that happens in small portions, because somebody could press a key.

use crate::exact::{Exact, Place, Whole};
use crate::number::{Bound, F};
use crate::path::{Path, LONGEST};
use crate::view::View;
use crate::walk::{self, End, Walk};
use alloc::vec;
use alloc::vec::Vec;
use core::cell::Cell;
use core::cmp::Reverse;
use core::mem::take;

/// nothing is known about this point yet. all others have the number of rounds until they
/// are out, or one of these
pub const UNKNOWN: u32 = 0;
/// it is still inside after `limit` rounds
const OPEN: u32 = u32::MAX;
/// it never gets out
const INSIDE: u32 = u32::MAX - 1;
/// it needs more than 53 bits. the other bits say how many rounds it did before that
const UNSURE: u32 = 1 << 31;

/// one of so many points in each direction for the first pass
const FIRST_STEP: usize = 8;
/// and so many are enough to see where to go on
const SKETCH: usize = 4;
const FIRST_LIMIT: u32 = 1024;
/// with more space than this between the points, it's faster without a path
const SHALLOW: Bound = Bound::power(-20);
/// a path is good for views that are up to 2^this times smaller
const STEPS_FOR_A_PATH: i32 = 10;
/// so many rounds take a while. if it isn't sure that they are needed, they come last
const MANY_ROUNDS: usize = 1 << 25;
/// if nobody got out, so many points try it again with the highest limit
const TRIES: usize = 32;
/// most points that 53 bits can't decide need fewer bits than this, apart from those that say
/// where they are
const ENOUGH_BITS: usize = 110;

/// column, and row << 16
type Spot = u32;

/// what the points are for that are to do
#[derive(Clone, Copy, PartialEq)]
enum Stage {
    Pass,
    /// with a higher limit or with another path
    Again,
    /// nobody got out yet, so a few of them go as far as possible
    Try,
    AllDigits,
}

pub struct Picture {
    pub view: View,
    /// for every point, row by row
    points: Vec<u32>,
    /// the same, but where nothing is known yet, there is what a point nearby has
    shown: Vec<u32>,
    /// nobody has to do more rounds than this
    pub limit: u32,
    /// this quarter comes first: right, down
    first: [bool; 2],
    /// the space between the points in this pass, and where the first one is
    step: usize,
    offset: [usize; 2],
    stage: Stage,
    /// the points that are to do now, from `at` on. those of the first quarter end at `split`
    todo: Vec<Spot>,
    at: usize,
    split: usize,
    /// all that are OPEN, and how many rounds each of them did at least
    open: Vec<Spot>,
    reach: u32,
    /// all that are UNSURE
    unsure: Vec<Spot>,
    /// how many points got out after more than 2^(i - 1) rounds, but not more than 2^i
    out: [usize; 32],
    /// how many points were unsure when they got their last path
    attempt: usize,
    /// a few points tried to get out with more rounds
    tried: bool,
    path: Option<Path>,
    /// the point that is calculated with all digits now, and how many rounds that did
    exact: Option<(Spot, u32, Exact)>,
    pub done: bool,
}

fn spot(column: usize, row: usize) -> Spot {
    (row << 16 | column) as Spot
}

fn column_and_row(spot: Spot) -> [usize; 2] {
    [spot as usize & 0xffff, spot as usize >> 16]
}

fn is_known(rounds: u32) -> bool {
    rounds != UNKNOWN && !(UNSURE..INSIDE).contains(&rounds)
}

/// so many rounds aren't more than 2^this
fn bits(rounds: u32) -> usize {
    rounds.next_power_of_two().ilog2() as usize
}

impl Picture {
    pub fn new(view: View) -> Picture {
        let mut points = vec![UNKNOWN; view.columns * view.rows];
        for i in view.never_out() {
            points[i] = INSIDE;
        }
        Picture {
            view,
            shown: points.clone(),
            points,
            limit: FIRST_LIMIT,
            first: [false; 2],
            step: 2 * FIRST_STEP,
            offset: [0; 2],
            stage: Stage::Pass,
            todo: Vec::new(),
            at: 0,
            split: 0,
            open: Vec::new(),
            reach: u32::MAX,
            unsure: Vec::new(),
            out: [0; 32],
            attempt: usize::MAX,
            tried: false,
            path: None,
            exact: None,
            done: false,
        }
    }

    /// a quarter of it, with what is known about that already
    pub fn quarter(&mut self, [right, down]: [bool; 2]) -> Picture {
        let mut inner = Picture::new(self.view.quarter([right, down]));
        let [columns, rows] = [self.view.columns, self.view.rows];
        let start = [if right { columns } else { 0 }, if down { rows } else { 0 }];
        for row in 0..rows {
            for column in 0..columns {
                let [x, y] = [start[0] + column, start[1] + row];
                let from = y / 2 * columns + x / 2;
                inner.shown[row * columns + column] = self.shown[from];
                if x % 2 == 0 && y % 2 == 0 && self.points[from] != UNKNOWN {
                    inner.found(spot(column, row), self.points[from]);
                }
            }
        }
        (inner.limit, inner.reach) = (self.limit, self.reach);
        inner.path = self.path.take();
        // the points of the complete passes are twice as far away from each other now
        let is_complete = self.stage != Stage::Pass || self.at == self.todo.len();
        inner.step = (if is_complete { 2 } else { 4 } * self.step).min(2 * FIRST_STEP);
        let around = 4 * FIRST_STEP;
        inner.offset = [0, 1].map(|i| (2 * self.offset[i] + around - start[i] % around) % around);
        inner.show_known();
        inner
    }

    /// a view of another size around the same middle, with what is known about it from here
    pub fn fitted(&self, view: View) -> Picture {
        let mut new = Picture::new(view);
        new.limit = self.limit;
        let e = new.view.e.max(self.view.e);
        let [space, old_space] = [&new.view, &self.view].map(|view| view.space << (e - view.e));
        // which column or row of the old one is that?
        let nearest = |i: usize, size: usize, old_size: usize| {
            let twice = (2 * i as i64 + 1 - size as i64) * space + old_size as i64 * old_space;
            usize::try_from(twice.div_euclid(2 * old_space)).ok().filter(|i| *i < old_size)
        };
        let [columns, rows] = [new.view.columns, new.view.rows];
        for i in 0..new.shown.len() {
            let x = nearest(i % columns, columns, self.view.columns);
            let y = nearest(i / columns, rows, self.view.rows);
            if let (Some(x), Some(y)) = (x, y) {
                new.shown[i] = self.shown[y * self.view.columns + x];
            }
        }
        new.show_known();
        new
    }

    /// nobody calculates these again, so nobody else would show them
    fn show_known(&mut self) {
        for (shown, rounds) in self.shown.iter_mut().zip(&self.points) {
            if is_known(*rounds) {
                *shown = *rounds;
            }
        }
    }

    /// how many rounds it takes there, or `limit` if that isn't enough. UNKNOWN if nobody has
    /// an idea yet
    pub fn shown(&self, column: usize, row: usize) -> u32 {
        self.shown[row * self.view.columns + column].min(self.limit)
    }

    /// is there something everywhere, even if it is rough?
    pub fn is_rough(&self) -> bool {
        self.step < FIRST_STEP || self.step == FIRST_STEP && self.stage != Stage::Pass
    }

    /// all that is shown, apart from what is black
    pub fn numbers(&self) -> Vec<u32> {
        self.shown.iter().copied().filter(|rounds| *rounds != UNKNOWN && *rounds < self.limit).collect()
    }

    /// the same for all points, row by row. only right when it is done
    pub fn rounds(&self) -> impl Iterator<Item = u32> + '_ {
        self.points.iter().map(|rounds| (*rounds).min(self.limit))
    }

    /// the quarter with the most to see, as far as that is known. None if nothing is there
    pub fn busiest(&self) -> Option<[bool; 2]> {
        let [columns, rows] = [self.view.columns, self.view.rows];
        // how often two neighbors are really different
        let mut edges = [0; 4];
        for (row, line) in self.shown.chunks(columns).enumerate() {
            let below = self.shown.get((row + 1) * columns..).unwrap_or(&[]);
            for (column, here) in line.iter().enumerate() {
                let others = [line.get(column + 1), below.get(column)];
                let edge = others.into_iter().flatten().filter(|there| here.abs_diff(**there) > 1).count();
                edges[(2 * row >= rows) as usize * 2 + (2 * column >= columns) as usize] += edge;
            }
        }
        let most = (0..4).max_by_key(|i| edges[*i]).filter(|i| edges[*i] > 0)?;
        Some([most % 2 == 1, most >= 2])
    }

    /// this quarter is more important than the others now
    pub fn put_first(&mut self, quarter: [bool; 2]) {
        self.first = quarter;
        self.sort();
    }

    fn sort(&mut self) {
        let (size, first) = ([self.view.columns, self.view.rows], self.first);
        let is_later = |spot: &Spot| {
            let at = column_and_row(*spot);
            [0, 1].map(|i| 2 * at[i] >= size[i]) != first
        };
        let todo = &mut self.todo[self.at..];
        todo.sort_by_key(is_later);
        self.split = self.at + todo.partition_point(|spot| !is_later(spot));
    }

    /// calculates as long as there is time left. false if everything is known
    pub fn work(&mut self, time_left: &mut dyn FnMut() -> bool) -> bool {
        while !self.done && time_left() {
            self.portion(time_left);
        }
        !self.done
    }

    /// only as much as somebody needs who goes on into the first quarter
    pub fn sketch(&mut self, time_left: &mut dyn FnMut() -> bool) {
        let is_passed = |p: &Picture| p.stage != Stage::Pass || p.at >= p.split;
        let is_enough = |p: &Picture| p.step < SKETCH || p.step == SKETCH && is_passed(p);
        while !self.done && !is_enough(self) && time_left() {
            self.portion(time_left);
        }
    }

    fn portion(&mut self, time_left: &mut dyn FnMut() -> bool) {
        if self.exact.is_some() {
            self.go_on_with_all_digits();
        } else if self.at == self.todo.len() {
            self.plan();
        } else if self.stage == Stage::AllDigits {
            let spot = self.todo[self.at];
            self.at += 1;
            let exact = Exact::new(&place(&self.view, spot), self.view.e, self.view.e + ENOUGH_BITS);
            self.exact = Some((spot, 1, exact));
        } else if self.prepare_path() {
            self.walk(time_left);
        }
    }

    fn found(&mut self, spot: Spot, rounds: u32) {
        self.points[index(&self.view, spot)] = rounds;
        match rounds {
            INSIDE => {}
            OPEN => {
                self.open.push(spot);
                self.reach = self.reach.min(self.goal());
            }
            _ if rounds >= UNSURE => self.unsure.push(spot),
            _ => self.out[bits(rounds)] += 1,
        }
    }

    /// what comes next, now that nothing is left to do?
    fn plan(&mut self) {
        let last = self.step == 1;
        let out: usize = self.out.iter().sum();
        if self.stage == Stage::Try && out > 0 {
            self.limit = LONGEST; // it was worth it
        }
        // nobody has to go so far if nobody gets out there
        while self.limit > FIRST_LIMIT && self.out[bits(self.limit) - 3..].iter().all(|n| *n == 0) {
            self.limit /= 4;
        }
        (self.at, self.split, self.stage) = (0, 0, Stage::Again);
        self.todo.clear();
        // if many are unsure, there is a place in this view that needs a path of its own. that
        // takes as long as some points with all digits
        let some = if last { 2 + 1000 / self.view.e } else { self.points.len() / self.step.pow(2) / 8 };
        if self.unsure.len() > some && self.unsure.len() < self.attempt - self.attempt / 8 {
            self.attempt = self.unsure.len();
            self.path = Some(self.path_from(self.unsure.iter().copied()));
            self.todo = take(&mut self.unsure);
            return self.sort();
        }
        // points that get out late are a sign that there are more of them
        let late: usize = self.out[bits(self.limit) - 1..].iter().sum();
        let is_quick = self.open.len() * 4 * self.limit as usize <= MANY_ROUNDS;
        if late * 500 > out + self.open.len() && self.limit < LONGEST && (is_quick || last) {
            self.limit *= 4;
        }
        if self.reach < self.limit && !self.open.is_empty() {
            (self.todo, self.reach) = (take(&mut self.open), u32::MAX);
            for spot in &self.todo {
                self.points[index(&self.view, *spot)] = UNKNOWN;
            }
            return self.sort();
        }
        if out == 0 && !self.tried && !self.open.is_empty() {
            (self.stage, self.tried) = (Stage::Try, true);
            let open = take(&mut self.open);
            let parts = open.chunks(open.len().div_ceil(TRIES)).map(|some| some.split_at(1));
            let (tries, others): (Vec<&[Spot]>, Vec<&[Spot]>) = parts.unzip();
            (self.todo, self.open) = (tries.concat(), others.concat());
            return;
        }
        if !last {
            self.next_pass();
        } else {
            self.stage = Stage::AllDigits;
            self.todo = take(&mut self.unsure);
            self.done = self.todo.is_empty();
        }
        self.sort();
    }

    /// half as much space between the points
    fn next_pass(&mut self) {
        self.stage = Stage::Pass;
        self.step /= 2;
        self.attempt = usize::MAX;
        if self.is_shallow() {
            self.path = None;
        }
        let [x, y] = self.offset.map(|offset| offset % self.step);
        for row in (y..self.view.rows).step_by(self.step) {
            for column in (x..self.view.columns).step_by(self.step) {
                if self.points[row * self.view.columns + column] == UNKNOWN {
                    self.todo.push(spot(column, row));
                }
            }
        }
    }

    fn is_shallow(&self) -> bool {
        self.view.distance(self.view.space) > SHALLOW
    }

    /// a path from one of these points: the one that stays inside for the longest time, as far
    /// as we know
    fn path_from(&self, spots: impl Iterator<Item = Spot>) -> Path {
        let size = [self.view.columns, self.view.rows];
        let value = |spot: &Spot| {
            let rounds = self.points[index(&self.view, *spot)];
            let rounds = if rounds >= INSIDE { self.limit } else { rounds & !UNSURE };
            // the more others are close to it, the better
            let [column, row] = column_and_row(*spot);
            (rounds, Reverse(column.abs_diff(size[0] / 2) + row.abs_diff(size[1] / 2)))
        };
        let spot = spots.max_by_key(value).unwrap_or(0);
        let [x, y] = size.map(|n| n as i64 * self.view.space);
        // every point of the view is closer to it than this
        let largest = self.view.distance(x + y);
        let bits = self.view.e + 64 + STEPS_FOR_A_PATH as usize;
        Path::new(place(&self.view, spot), self.view.e, bits, largest)
    }

    /// how far away the first point of this view is from the center of the path, times 2^-e.
    /// None if the path isn't made for this view
    fn place_on(&self, path: &Path) -> Option<[i64; 2]> {
        let (view, more) = (&self.view, self.view.e.checked_sub(path.e)?);
        let away = |n: &Whole, i: usize| {
            let away = n.minus(&path.center[i].shifted(more)).small()?;
            (away.unsigned_abs() < 1 << 60).then_some(away)
        };
        let (x, y) = (away(&view.x, 0)?, away(&view.y, 1)?);
        let [wide, high] = [view.columns, view.rows].map(|n| n as i64 * view.space);
        let far = view.distance(x.abs().max((x + wide).abs()) + y.abs().max((y - high).abs()));
        (far <= path.largest && path.largest <= far.times_power(STEPS_FOR_A_PATH)).then_some([x, y])
    }

    /// true if there is a path that is long enough, or if none is needed
    fn prepare_path(&mut self) -> bool {
        if self.path.is_none() && self.is_shallow() {
            return true;
        }
        if self.path.as_ref().is_none_or(|path| self.place_on(path).is_none()) {
            let spots = (0..self.points.len()).map(|i| spot(i % self.view.columns, i / self.view.columns));
            self.path = Some(self.path_from(spots));
        }
        let goal = self.goal();
        let Some(path) = &mut self.path else { return false };
        path.extend((path.len() + 64).min(goal));
        path.done || path.len() >= goal
    }

    fn goal(&self) -> u32 {
        if self.stage == Stage::Try {
            LONGEST
        } else {
            self.limit
        }
    }

    /// the points that are to do now, as many as there is time for
    fn walk(&mut self, time_left: &mut dyn FnMut() -> bool) {
        let (view, goal) = (&self.view, self.goal());
        let path = self.path.as_ref().and_then(|path| Some((path, self.place_on(path)?)));
        // where the first point of the view is, and where the path starts. without a path the
        // numbers of the view are small
        let (start, [cx, cy]) = match path {
            Some((path, start)) => (start, [path.stops[1].x * F(0.5), path.stops[1].y * F(0.5)]),
            None => ([&view.x, &view.y].map(|n| n.small().unwrap_or(0)), [F::ZERO; 2]),
        };
        let end = if self.at < self.split { self.split } else { self.todo.len() };
        let (todo, at) = (&self.todo[..end], Cell::new(self.at));
        // the time is only interesting after some work, because looking at the clock takes time
        let work = Cell::new(0);
        let mut enough = false;
        let more = || {
            if work.get() > 20000 {
                work.set(0);
                enough = !time_left();
            }
            let spot = *todo.get(at.get()).filter(|_| !enough)?;
            at.set(at.get() + 1);
            let [column, row] = column_and_row(spot).map(|n| n as i64 * view.space);
            let delta = view.delta(start[0] + column, start[1] - row);
            let [x, y] = delta.small();
            Some(Walk::new(spot as usize, goal, [cx + x, cy + y], delta, path.map(|(path, _)| path)))
        };
        let mut found = Vec::new();
        walk::run(more, |walk, end| {
            work.set(work.get() + 500 + walk.rounds() as usize);
            let rounds = match end {
                End::Out(rounds) => rounds,
                End::Inside => INSIDE,
                End::Open => OPEN,
                End::Unsure => UNSURE | walk.rounds(),
            };
            found.push((walk.id as Spot, rounds));
        });
        self.at = at.get();
        for (spot, rounds) in found {
            self.found(spot, rounds);
            self.paint(spot);
        }
    }

    /// some rounds of the one point that needs all digits
    fn go_on_with_all_digits(&mut self) {
        let Some((spot, rounds, exact)) = &mut self.exact else { return };
        let easy = exact.run(256.min(self.limit - *rounds), Bound::ZERO, |_| ());
        *rounds += easy;
        let mut place = exact.round();
        // with very many digits nothing is easy, and every round takes long
        for _ in 0..if easy > 0 { 0 } else { 256 / (exact.bits() / 64) } {
            if place == Place::Inside && *rounds < self.limit {
                *rounds += 1;
                place = exact.round();
            }
        }
        let result = match place {
            Place::Inside if *rounds < self.limit => {
                *rounds += 1;
                return;
            }
            Place::Inside => OPEN,
            Place::Out => *rounds,
            // well, more digits than that then
            Place::Unsure => {
                let bits = 2 * exact.bits();
                (*rounds, *exact) = (1, Exact::new(&self::place(&self.view, *spot), self.view.e, bits));
                return;
            }
        };
        let spot = *spot;
        self.exact = None;
        self.found(spot, result);
        self.paint(spot);
    }

    /// shows a point that is new, also where nothing better is known around it
    fn paint(&mut self, spot: Spot) {
        let [column, row] = column_and_row(spot);
        let rounds = match self.points[index(&self.view, spot)] {
            // most of these are out soon after that
            unsure @ UNSURE..INSIDE => unsure & !UNSURE,
            rounds => rounds,
        };
        // nobody else cares about what is in front of the first ones
        let from = [column, row].map(|n| if n < self.step { 0 } else { n });
        let to =
            [(column, self.view.columns), (row, self.view.rows)].map(|(n, end)| (n + self.step).min(end));
        for y in from[1]..to[1] {
            for x in from[0]..to[0] {
                let i = y * self.view.columns + x;
                if (x, y) == (column, row) || !is_known(self.points[i]) {
                    self.shown[i] = rounds;
                }
            }
        }
    }
}

fn index(view: &View, spot: Spot) -> usize {
    let [column, row] = column_and_row(spot);
    row * view.columns + column
}

fn place(view: &View, spot: Spot) -> [Whole; 2] {
    let [column, row] = column_and_row(spot);
    view.point(column, row)
}
