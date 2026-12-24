//! Is every point right? Here the same is calculated in the most boring way there is

use crate::exact::{Exact, Place, Whole};
use crate::loops;
use crate::number::{Bound, Wide, F};
use crate::path::{Path, Stop};
use crate::picture::{Picture, UNKNOWN};
use crate::view::View;
use crate::walk::{End, Walk};
use std::string::{String, ToString};
use std::time::Instant;
use std::vec::Vec;
use std::{format, println, vec};

mod follow;
mod keys;

/// small and always the same numbers, see xorshift
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() >> 32) as usize % n
    }

    /// from -1 to 1
    fn part(&mut self) -> f64 {
        (self.next() as i64) as f64 / 2f64.powi(63)
    }
}

/// a whole number like in school, only with digits up to 2^32. the lowest one comes first
#[derive(Clone, PartialEq, Debug)]
struct Big {
    minus: bool,
    digits: Vec<u32>,
}

impl Big {
    fn new(minus: bool, mut digits: Vec<u32>) -> Big {
        while digits.last() == Some(&0) {
            digits.pop();
        }
        Big { minus: minus && !digits.is_empty(), digits }
    }

    fn parse(text: &str) -> Big {
        let ten = Big::new(false, vec![10]);
        let digits = text.trim_start_matches('-');
        let n = digits.bytes().fold(Big::new(false, vec![]), |n, b| {
            n.times(&ten).plus(&Big::new(false, vec![(b - b'0') as u32]))
        });
        Big { minus: digits.len() < text.len(), ..n }
    }

    fn times(&self, other: &Big) -> Big {
        let mut digits = vec![0; self.digits.len() + other.digits.len() + 1];
        for (i, a) in self.digits.iter().enumerate() {
            let mut carry = 0;
            for (k, b) in other.digits.iter().chain(&[0]).enumerate() {
                let sum = *a as u64 * *b as u64 + digits[i + k] as u64 + carry;
                (digits[i + k], carry) = (sum as u32, sum >> 32);
            }
        }
        Big::new(self.minus != other.minus, digits)
    }

    fn is_less(&self, other: &Big) -> bool {
        let key = |n: &Big| (n.digits.len(), n.digits.iter().rev().copied().collect::<Vec<_>>());
        key(self) < key(other)
    }

    fn plus(&self, other: &Big) -> Big {
        let (large, small) = if self.is_less(other) { (other, self) } else { (self, other) };
        let sign = if large.minus == small.minus { 1 } else { -1 };
        let mut carry = 0;
        let digits = large.digits.iter().enumerate().map(|(i, d)| {
            let sum = *d as i64 + sign * small.digits.get(i).copied().unwrap_or(0) as i64 + carry;
            carry = sum >> 32;
            sum as u32
        });
        let mut digits: Vec<u32> = digits.collect();
        digits.push(carry as u32);
        Big::new(large.minus, digits)
    }

    fn negative(&self) -> Big {
        Big::new(!self.minus, self.digits.clone())
    }

    /// of the absolute value
    fn log2(&self) -> f64 {
        let part = self.digits.iter().rev().take(4).fold(0.0, |n, d| n * 2f64.powi(32) + *d as f64);
        part.log2() + 32.0 * self.digits.len().saturating_sub(4) as f64
    }

    /// n * 2^(e + 32 * behind), without what is behind that
    fn from(n: f64, e: i64, behind: usize) -> Big {
        let bits = n.to_bits();
        let mantissa = if bits << 1 == 0 { 0 } else { bits << 12 >> 12 | 1 << 52 };
        let shift = (bits << 1 >> 53) as i64 - 1023 - 52 + e + 32 * behind as i64;
        let (zeros, bits) = (shift.div_euclid(32) as isize, shift.rem_euclid(32));
        let digits = Big::new(n < 0.0, vec![mantissa as u32, (mantissa >> 32) as u32]);
        digits.times(&Big::new(false, vec![1 << bits])).moved(zeros)
    }

    /// with `zeros` more digits, or without the last ones
    fn moved(&self, zeros: isize) -> Big {
        let digits = match zeros {
            0.. => [vec![0; zeros as usize], self.digits.clone()].concat(),
            _ => self.digits.get(-zeros as usize..).unwrap_or(&[]).to_vec(),
        };
        Big::new(self.minus, digits)
    }
}

/// one point on its way, with more than enough digits for the depths and rounds in here
struct Point {
    /// so many digits of z are behind the point
    behind: usize,
    c: [Big; 2],
    z: [Big; 2],
}

impl Point {
    fn new(c: &[Whole; 2], e: usize) -> Point {
        let behind = e / 32 + 20;
        let scale = Big::new(false, vec![1 << (31 - e % 32)]).times(&Big::new(false, vec![2]));
        let zeros = (behind - 1 - e / 32) as isize;
        let c = [0, 1].map(|i| Big::parse(&c[i].to_string()).times(&scale).moved(zeros));
        Point { behind, z: c.clone(), c }
    }

    /// false if it is out already
    fn round(&mut self) -> bool {
        let digits = self.behind as isize;
        let [x, y] = &self.z;
        let (xx, yy, xy) = (x.times(x), y.times(y), x.times(y));
        if !xx.plus(&yy).is_less(&Big::new(false, vec![4]).moved(2 * digits)) {
            return false;
        }
        self.z = [
            xx.plus(&yy.negative()).moved(-digits).plus(&self.c[0]),
            xy.plus(&xy).moved(-digits).plus(&self.c[1]),
        ];
        true
    }

    /// after `rounds` of them. the first one goes from 0 to c
    fn after(c: &[Whole; 2], e: usize, rounds: u32) -> Point {
        let mut point = Point::new(c, e);
        (1..rounds).for_each(|_| assert!(point.round()));
        point
    }

    /// log2 of the distance between z and `other`, which is times 2^-(32 * behind) too
    fn distance(&self, other: &[Big; 2]) -> f64 {
        let [x, y] = [0, 1].map(|i| self.z[i].plus(&other[i].negative()).log2() - 32.0 * self.behind as f64);
        let most = x.max(y);
        if most == f64::NEG_INFINITY {
            most
        } else {
            most + ((x - most).exp2().hypot((y - most).exp2())).log2()
        }
    }
}

/// the first n with |z_n| >= 2, or `limit`
fn right(c: &[Whole; 2], e: usize, limit: u32) -> u32 {
    let mut point = Point::new(c, e);
    (1..limit).find(|_| !point.round()).unwrap_or(limit)
}

/// finishes a picture and compares some of its points, all if `every` is 1
fn check(picture: &mut Picture, every: usize, name: &str) {
    picture.work(&mut || true);
    let (view, limit) = (picture.view.clone(), picture.limit);
    let numbers: Vec<u32> = picture.rounds().collect();
    for (i, rounds) in numbers.iter().enumerate() {
        let (column, row) = (i % view.columns, i / view.columns);
        assert_eq!(*rounds, picture.shown(column, row), "{name}: {column} {row} looks different");
        // black ones take the longest
        if i % every != 0 || *rounds == limit && i % (every * 7) != 0 {
            continue;
        }
        let point = view.point(column, row);
        if point[1] == Whole::new(0) {
            continue; // most of them never get out, but too few digits may say something else
        }
        // black ones can take a million rounds, that would be too slow here
        let most = if *rounds == limit { limit.min(10000) } else { limit };
        let right = right(&point, view.e, most);
        assert_eq!((*rounds).min(most), right, "{name}: {column} {row} of {} x {}", view.columns, view.rows);
    }
}

fn letters(way: &[[bool; 2]]) -> String {
    way.iter().map(|[right, down]| (b'1' + *right as u8 + 2 * *down as u8) as char).collect()
}

/// goes wherever something is going on, never has the same time for that, and looks closely
/// from time to time
fn random_dive(seed: u64, size: [usize; 2], depth: usize, every: usize) {
    let mut random = Random(seed * 7919);
    let mut picture = Picture::new(View::first(size[0], size[1]));
    let mut way = vec![];
    for step in 0..=depth {
        let mut portions = random.below(12);
        picture.work(&mut || {
            portions = portions.saturating_sub(1);
            portions > 0
        });
        if step == depth || random.below(9) == 0 {
            check(&mut picture, every, &letters(&way));
        }
        let busiest = picture.busiest().unwrap_or([false; 2]);
        let quarter = if random.below(4) == 0 { [random.below(2) == 0, busiest[1]] } else { busiest };
        way.push(quarter);
        picture = picture.quarter(quarter);
        if random.below(8) == 0 {
            let [columns, rows] = size.map(|n| n / 2 + 1 + random.below(n));
            picture = picture.fitted(picture.view.fitted(columns, rows));
        }
        if random.below(3) == 0 {
            picture.put_first([random.below(2) == 0, random.below(2) == 0]);
        }
    }
}

/// the way to a point, for a picture of this size
fn way_to(size: [usize; 2], x: f64, y: f64, depth: usize) -> Vec<[bool; 2]> {
    let mut view = View::first(size[0], size[1]);
    let part = |n: &Whole, e: usize| n.to_string().parse::<f64>().unwrap() * 2f64.powi(-(e as i32));
    let quarter = |_| {
        let half = size.map(|n| (n as i64 * view.space) as f64 * 2f64.powi(-(view.e as i32) - 1));
        let quarter = [x >= part(&view.x, view.e) + half[0], y < part(&view.y, view.e) - half[1]];
        view = view.quarter(quarter);
        quarter
    };
    (0..depth).map(quarter).collect()
}

fn picture_at(size: [usize; 2], way: &[[bool; 2]]) -> Picture {
    let first = View::first(size[0], size[1]);
    Picture::new(way.iter().fold(first, |view, quarter| view.quarter(*quarter)))
}

#[test]
fn whole_numbers() {
    let mut random = Random(1);
    let mut small = || random.next() as i64 >> random.below(64);
    let big = |n: &Whole| Big::parse(&n.to_string());
    for _ in 0..5000 {
        let [a, b, c, d, n] = [0; 5].map(|_| small());
        let (by, zeros) = (small().unsigned_abs() as usize % 300, small().unsigned_abs() as usize % 150);
        assert_eq!(
            Whole::new(a).shifted(64).plus(b).to_string(),
            ((a as i128) << 64).wrapping_add(b as i128).to_string()
        );
        let (a, b) = (Whole::new(a).shifted(zeros).plus(b), Whole::new(c).shifted(by).plus(d));
        assert_eq!(big(&a.minus(&b)), big(&a).plus(&big(&b).negative()));
        assert_eq!(big(&a.plus(n)), big(&a).plus(&Big::parse(&n.to_string())));
        assert_eq!(
            big(&a.shifted(by)),
            Big::new(false, vec![1 << (by % 32)]).moved(by as isize / 32).times(&big(&a))
        );
        assert_eq!((a.small(), a.is_negative()), (a.to_string().parse().ok(), big(&a).minus));
        // back again, and what is lost is less than one
        assert_eq!(a.shifted(by).shifted_back(by), a);
        let lost = a.minus(&a.shifted_back(by).shifted(by));
        assert!(!lost.is_negative() && lost.minus(&Whole::new(1).shifted(by)).is_negative());
    }
}

#[test]
fn bounds_are_never_too_small() {
    let mut random = Random(2);
    for _ in 0..100000 {
        let [a, b] = [0; 2].map(|_| random.part().abs() * 2f64.powi(random.below(80) as i32 - 40));
        let (x, y) = (Bound::above(F(a)), Bound::above(F(b)));
        for (bound, right) in [(x, a), (x + y, a + b), (x * y, a * b), (x.inverse(), 1.0 / a)] {
            let more = bound.f().0 / right - 1.0;
            assert!((-1e-15..1e-8).contains(&more) || bound == x.inverse(), "{a} {b}: {more}");
        }
        let one = (x * x.inverse()).f().0;
        assert!((1.0..1.0 + 1e-8).contains(&one), "{a}: {one}");
        assert_eq!(x < y, x.f() < y.f());
    }
    assert!(Bound::above(F(1e-310)).f().0 >= 1e-310);
}

#[test]
fn all_digits() {
    let mut random = Random(3);
    for e in [3, 40, 56, 57, 119, 120, 121, 184, 185, 250, 300, 370, 430, 500, 700] {
        for i in 0..16 {
            // somewhere in the shape or around it
            let mut part = |from: i64, to: i64| {
                let first = from + random.below((to - from) as usize) as i64;
                (0..e.max(20) / 20)
                    .fold(Whole::new(first), |n, _| n.shifted(20).plus(random.below(1 << 20) as i64))
            };
            let (c, e) = ([part(-1900, 400), part(-1100, 1100)], e.max(20) / 20 * 20 + 10);
            let limit = 700;
            let right = right(&c, e, limit);
            // with fewer digits it may say that it doesn't know
            let mut exact = Exact::new(&c, e, e + [0, 60, 200][i % 3]);
            let mut rounds = 1;
            let end = loop {
                rounds += exact.run(limit - rounds, Bound::ZERO, |_| ());
                let behind = exact.bits() / 32 + 20;
                if rounds % 7 == 0 {
                    let point = Point::after(&c, e, rounds);
                    let scale = Big::new(false, vec![1 << ((32 * behind - exact.bits()) % 32)]);
                    let zeros = (point.behind as isize) - (exact.bits() / 32) as isize - 1;
                    let z = exact.z().map(|n| Big::parse(&n.to_string()).times(&scale).moved(zeros));
                    let (distance, wrong) = (point.distance(&z), exact.wrong.log2());
                    assert!(distance <= wrong, "{c:?} {rounds}: 2^{distance}, not 2^{wrong}");
                }
                match exact.round() {
                    Place::Inside if rounds + 1 < limit => rounds += 1,
                    Place::Inside => break limit,
                    Place::Out => break rounds,
                    Place::Unsure => break UNKNOWN,
                }
            };
            assert!(end == right || end == UNKNOWN && i % 3 < 2, "{c:?}, {e} bits: {end}, not {right}");
        }
    }
}

/// to where something is going on
fn fall(size: [usize; 2], depth: usize) -> Picture {
    let mut picture = picture_at(size, &[]);
    for _ in 0..depth {
        picture.work(&mut || true);
        let quarter = picture.busiest().unwrap();
        picture = picture.quarter(quarter);
    }
    picture
}

#[test]
fn walks_know_how_wrong_they_are() {
    let test = |depth: usize| {
        let mut random = Random(depth as u64 + 4);
        let mut picture = fall([24, 16], depth);
        picture.work(&mut || true);
        let view = &picture.view;
        // from the point that stays inside for the longest time
        let (i, most) = picture.rounds().enumerate().max_by_key(|(_, rounds)| *rounds).unwrap();
        let center = [i % view.columns, i / view.columns];
        let middle = view.point(center[0], center[1]);
        let largest = view.distance(view.space * 40);
        let mut path = Path::new(middle.clone(), view.e, view.e + 70, largest);
        path.extend(most.min(4000));
        let mut closest = f64::NEG_INFINITY;
        for i in 0..150 {
            let [column, row] = [random.below(view.columns), random.below(view.rows)];
            let away = |n: usize, i: usize| (n as i64 - center[i] as i64) * view.space;
            let delta = view.delta(away(column, 0), -away(row, 1));
            let ([dx, dy], goal) = (delta.small(), 1 + random.below(3000) as u32);
            let c = [path.stops[1].x * F(0.5) + dx, path.stops[1].y * F(0.5) + dy];
            let mut walk = Walk::new(i, goal, c, delta, (depth > 0).then_some(&path));
            let end = walk.run();
            let point = Point::after(&view.point(column, row), view.e, walk.rounds());
            // it is so far away from where the path is
            let mut z = [walk.d.x, walk.d.y].map(|n| Big::from(n.0, 512 * walk.d.far as i64, point.behind));
            if let Some(m @ 1..) = walk.m {
                let start = Point::after(&middle, view.e, m);
                z = [0, 1].map(|i| z[i].plus(&start.z[i]));
            }
            let (distance, wrong) = (point.distance(&z), walk.wrong.log2());
            assert!(distance <= wrong, "{depth}: {column} {row} {end:?}, 2^{distance} and not 2^{wrong}");
            closest = closest.max(distance - wrong);
        }
        println!("{depth}: up to 2^{closest:.1} of what they say");
    };
    std::thread::scope(|scope| {
        for depth in [0, 1, 5, 12, 20, 33, 47, 70, 120, 250, 530] {
            scope.spawn(move || test(depth));
        }
    });
}

#[test]
fn loops_in_assembler() {
    let mut random = Random(5);
    let mut rounds = [0; 2];
    for _ in 0..20000 {
        let mut pair = loops::EMPTY;
        let mut stops = [vec![], vec![]];
        let small = 2f64.powi(-(random.below(70) as i32));
        for (i, stops) in stops.iter_mut().enumerate() {
            (pair.add_x[i], pair.add_y[i]) = (F(random.part() - 0.7), F(random.part()));
            (pair.x[i], pair.y[i]) = (pair.add_x[i], pair.add_y[i]);
            pair.wrong[i] = F(random.part().abs() * 2f64.powi(-(random.below(60) as i32)));
            pair.noise[i] = loops::PLAIN_NOISE;
            pair.low[i] = F(2f64.powi(-(random.below(20) as i32)));
            let (mut x, mut y) = (0.0, 0.0);
            for _ in 0..1 + random.below(60) {
                stops.push(Stop { x: F(2.0 * x), y: F(2.0 * y) });
                (x, y) = (x * x - y * y + pair.x[i].0, 2.0 * x * y + pair.y[i].0);
            }
        }
        let most = random.below(200) as u32;
        let (mut fast, mut slow) = (pair, pair);
        let done = loops::plain(&mut fast, most);
        assert_eq!(done, loops::slow::plain(&mut slow, most), "{pair:?}");
        assert_eq!(format!("{fast:?}"), format!("{slow:?}"), "{pair:?}");
        rounds[0] += done.0;
        for i in 0..2 {
            (pair.x[i], pair.y[i]) = (F(random.part() * small), F(random.part() * small));
            (pair.add_x[i], pair.add_y[i]) = (F(random.part() * small), F(random.part() * small));
        }
        let (mut fast, mut slow) = (pair, pair);
        // the first one is at 0, there they are never near
        let stops = [&stops[0][1..], &stops[1][1..]];
        let done = loops::near(&mut fast, stops);
        assert_eq!(done, loops::slow::near(&mut slow, stops), "{pair:?}");
        assert_eq!(format!("{fast:?}"), format!("{slow:?}"), "{pair:?}");
        rounds[1] += done.0;
    }
    assert!(rounds.iter().all(|rounds| *rounds > 50000), "{rounds:?}");
}

#[test]
fn inside_is_noticed() {
    // in circles of 1, 2, 3, 4, 5 and 3 places
    for (x, y) in [(-0.1, 0.1), (-1.05, 0.05), (-0.12, 0.74), (-1.31, 0.0), (-0.51, 0.56), (-1.755, 0.001)] {
        let mut walk = Walk::new(0, 1 << 20, [F(x), F(y)], Wide::ZERO, None);
        assert_eq!(walk.run(), End::Inside, "{x} {y}");
        assert!(walk.rounds() < 10000, "{x} {y} took {}", walk.rounds());
    }
    // these stay inside too, but nothing around them does. so nobody can say it for sure
    for (x, y) in [(0.0, 1.0), (-2.0, 0.0), (-1.543689012692076, 0.0)] {
        assert_ne!(Walk::new(0, 1000, [F(x), F(y)], Wide::ZERO, None).run(), End::Inside, "{x} {y}");
    }
}

#[test]
fn difficult_places() {
    let places = [
        ("where the large one is open", 0.25, 0.0, vec![4, 12, 18]),
        ("between the two large ones", -0.75, 0.0, vec![4, 9, 12]),
        ("next to that", -0.75, 0.01, vec![8, 14]),
        ("the left end", -2.0, 0.0, vec![3, 20, 30]),
        ("the upper end", 0.0, 1.0, vec![6, 25, 44]),
        ("the last one of those that become smaller", -1.4011551890920506, 0.0, vec![8, 20, 35]),
        ("a small one", -1.7548776662466927, 0.0, vec![5, 10, 25]),
        ("a small one far from the axis", -0.1565201668337551, 1.0322471089228318, vec![9, 15, 30]),
        ("where a round one touches", -0.125, 0.649519052838329, vec![7, 13]),
    ];
    std::thread::scope(|scope| {
        for (name, x, y, depths) in places {
            for depth in depths {
                scope.spawn(move || {
                    check(
                        &mut picture_at([22, 15], &way_to([22, 15], x, y, depth)),
                        3,
                        &format!("{name}, {depth}"),
                    )
                });
            }
        }
    });
}

#[test]
fn nobody_is_forgotten() {
    // this one used to stay black. others were unsure at the same moment when it turned out that
    // everybody needs more rounds, and then nobody came back to it
    let way = "1433444344343444344434433344334".bytes().map(|b| [(b - b'1') % 2 == 1, b >= b'3']);
    let mut picture = picture_at([99, 66], &way.collect::<Vec<_>>());
    picture.sketch(&mut || true);
    assert_eq!(right(&picture.view.point(16, 24), picture.view.e, 50000), 46407);
    // it needs all digits, so this isn't the last word yet
    assert!((46300..=46407).contains(&picture.shown(16, 24)), "{}", picture.shown(16, 24));
}

#[test]
fn black_everywhere() {
    // used to crash: nobody gets out, so nobody has anything to do any more
    let inside = way_to([31, 18], -0.1, 0.1, 14);
    let mut picture = picture_at([31, 18], &inside);
    while !picture.done {
        for quarter in 0..4 {
            picture.put_first([quarter % 2 == 1, quarter >= 2]);
            let mut once = [true, false].into_iter();
            picture.work(&mut || once.next().unwrap_or(false));
        }
    }
    assert!(picture.rounds().all(|rounds| rounds == picture.limit));
    assert_eq!((picture.numbers(), picture.busiest()), (vec![], None));
    let mut picture = picture.quarter([true, true]);
    picture.work(&mut || true);
    assert!(picture.rounds().all(|rounds| rounds == picture.limit));
}

#[test]
fn another_size() {
    let mut random = Random(6);
    let mut view = View::first(120, 80);
    for i in 1..600 {
        let [columns, rows] = [1 + random.below(240), 1 + random.below(160)];
        let new = view.fitted(columns, rows);
        // both in units of the finer one
        let e = view.e.max(new.e);
        let edges = |view: &View| {
            let scale = |n: &Whole| n.shifted(1 + e - view.e);
            let far = |n: usize| Whole::new(n as i64 * view.space).shifted(e - view.e);
            let middle = [
                scale(&view.x).plus(((view.columns as i64 - 1) * view.space) << (e - view.e)),
                scale(&view.y).plus(-((view.rows as i64 - 1) * view.space) << (e - view.e)),
            ];
            (middle, [far(view.columns).small().unwrap(), far(view.rows).small().unwrap()])
        };
        let ((old_middle, old), (middle, size)) = (edges(&view), edges(&new));
        for i in 0..2 {
            let moved = middle[i].minus(&old_middle[i]).small().unwrap().abs();
            assert!(moved <= 4 << (e - new.e), "{i}: {moved}");
            // all of it is there
            assert!(size[i] >= old[i], "{i}: {} of {}", size[i], old[i]);
        }
        let more = [0, 1].map(|i| size[i] as f64 / old[i] as f64);
        assert!(more[0].min(more[1]) < 1.0001, "{more:?}");
        assert!(new.space % 2 == 0 && (1 << 17..=(1 << 18) + 2).contains(&new.space));
        view = if i % 40 == 0 { View::first(columns, rows) } else { new.quarter([i % 2 == 0, i % 3 == 0]) };
    }
}

#[test]
fn dives() {
    let sizes = [[30, 18], [31, 17], [16, 40], [47, 6]];
    let threads =
        (1..=16).map(|seed| std::thread::spawn(move || random_dive(seed, sizes[seed as usize % 4], 45, 3)));
    threads.collect::<Vec<_>>().into_iter().for_each(|thread| thread.join().unwrap());
}

#[test]
fn deep_dives() {
    // with these it calculates with more digits than the fast loops can, and |d| < 2^-512
    let threads = [(1, 130), (2, 290), (3, 560)]
        .map(|(seed, depth)| std::thread::spawn(move || random_dive(seed, [24, 14], depth, 40)));
    threads.into_iter().for_each(|thread| thread.join().unwrap());
}

#[test]
#[ignore = "takes a minute"]
fn many_dives() {
    let next = std::sync::atomic::AtomicU64::new(100);
    let start = Instant::now();
    std::thread::scope(|scope| {
        for _ in 0..12 {
            scope.spawn(|| {
                while start.elapsed().as_secs() < 40 {
                    let seed = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let size = [16 + seed as usize % 17, 2 * (4 + seed as usize % 7) + seed as usize / 5 % 2];
                    random_dive(seed, size, [30, 60, 110][seed as usize % 3], 5);
                }
            });
        }
    });
    println!("{} dives", next.into_inner() - 100);
}
