//! Which part of the plane is on the screen

use crate::exact::Whole;
use crate::number::{Bound, Wide, F};
use alloc::vec::Vec;

/// the first one shows everything: so much around -0.7, times 2^-FIRST_E
const FIRST_E: usize = 24;
const WIDTH: i64 = 46_137_344; // 2.75
const HEIGHT: i64 = 41_943_040; // 2.5
const MIDDLE: i64 = -11_744_051;

#[derive(Clone, Debug, PartialEq)]
pub struct View {
    /// the upper left point, as whole numbers times 2^-e. y goes up, rows go down
    pub x: Whole,
    pub y: Whole,
    pub e: usize,
    /// from one point to the next one, times 2^-e too. always even
    pub space: i64,
    pub columns: usize,
    pub rows: usize,
}

impl View {
    /// all of it, with a row exactly at y = 0
    pub fn first(columns: usize, rows: usize) -> View {
        let space = (WIDTH / columns as i64).max(HEIGHT / rows as i64) / 2 * 2 + 2;
        let x = MIDDLE - (columns as i64 - 1) * (space / 2);
        let y = (rows / 2) as i64 * space;
        View { x: Whole::new(x), y: Whole::new(y), e: FIRST_E, space, columns, rows }
    }

    pub fn point(&self, column: usize, row: usize) -> [Whole; 2] {
        [self.x.plus(column as i64 * self.space), self.y.plus(-(row as i64 * self.space))]
    }

    /// points with y = 0 from -2 to 1/4 never get out, that is easy to prove. but it is hard to
    /// calculate, because they jump around in there forever
    pub fn never_out(&self) -> Vec<usize> {
        let row = match self.y.small() {
            Some(y) if y % self.space == 0 && (0..self.rows as i64).contains(&(y / self.space)) => {
                y / self.space
            }
            _ => return Vec::new(),
        };
        let less = |a: &Whole, b: &Whole| a.minus(b).is_negative();
        let [from, to] = [Whole::new(-2).shifted(self.e), Whole::new(1).shifted(self.e - 2)];
        let inside = |column: &usize| {
            let [x, _] = self.point(*column, row as usize);
            less(&from, &x) && !less(&to, &x)
        };
        (0..self.columns).filter(inside).map(|column| row as usize * self.columns + column).collect()
    }

    /// a quarter of it, with twice as many points in both directions. half of the columns and
    /// half of the rows are the same as here
    pub fn quarter(&self, [right, down]: [bool; 2]) -> View {
        // half of the old size is all of the new one
        let [wide, high] = [self.columns, self.rows].map(|n| n as i64 * self.space);
        let x = self.x.shifted(1).plus(if right { wide } else { 0 });
        let y = self.y.shifted(1).plus(if down { -high } else { 0 });
        View { x, y, e: self.e + 1, ..self.clone() }
    }

    /// the same part of the plane on a screen of another size
    pub fn fitted(&self, columns: usize, rows: usize) -> View {
        const MORE: usize = 18;
        let sizes = [(self.columns, columns), (self.rows, rows)].map(|(old, new)| (old as i64, new as i64));
        // this isn't a whole number any more, so it gets some digits behind the point
        let [wide, high] = sizes.map(|(old, new)| ((old * self.space) << MORE) / new);
        // but only as many as it takes. else there would be more of them every time
        let less = wide.max(high).ilog2() as usize - 17;
        let space = (wide.max(high) >> less) / 2 * 2 + 2;
        let start = |start: &Whole, (old, new): (i64, i64), sign: i64| {
            let twice_the_middle = start.shifted(1).plus(sign * (old - 1) * self.space);
            twice_the_middle.shifted(MORE).shifted_back(less + 1).plus(-sign * (new - 1) * (space / 2))
        };
        let (x, y) = (start(&self.x, sizes[0], 1), start(&self.y, sizes[1], -1));
        View { x, y, e: self.e + MORE - less, space, columns, rows }
    }

    /// n * 2^-e
    pub fn distance(&self, n: i64) -> Bound {
        Bound::above(math(n)).times_power(-(self.e as i32))
    }

    /// (x + iy) * 2^-e
    pub fn delta(&self, x: i64, y: i64) -> Wide {
        let e = self.e as i32;
        let small = F::power(-(e % 512));
        Wide::new(math(x) * small, math(y) * small, -(e / 512))
    }
}

fn math(n: i64) -> F {
    F(rt::math::from_int(n))
}
