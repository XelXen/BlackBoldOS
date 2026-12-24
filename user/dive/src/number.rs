//! Numbers with 53 bits: `F` is one of them, `Wide` a pair that can be as small as it likes.
//! And `Bound`, which says how large something is at most.

use core::cmp::Ordering;
use core::ops::{Add, Mul, Neg, Sub};
use rt::math;

/// like f64, which is slow here (see `rt::math`)
#[derive(Clone, Copy, Debug)]
#[repr(transparent)]
pub struct F(pub f64);

impl Add for F {
    type Output = F;
    #[inline(always)]
    fn add(self, other: F) -> F {
        F(math::add(self.0, other.0))
    }
}

impl Sub for F {
    type Output = F;
    #[inline(always)]
    fn sub(self, other: F) -> F {
        F(math::subtract(self.0, other.0))
    }
}

impl Mul for F {
    type Output = F;
    #[inline(always)]
    fn mul(self, other: F) -> F {
        F(math::multiply(self.0, other.0))
    }
}

impl Neg for F {
    type Output = F;
    #[inline(always)]
    fn neg(self) -> F {
        F(math::negate(self.0))
    }
}

impl PartialEq for F {
    #[inline(always)]
    fn eq(&self, other: &F) -> bool {
        math::equal(self.0, other.0)
    }
}

impl PartialOrd for F {
    fn partial_cmp(&self, other: &F) -> Option<Ordering> {
        Some(match (self < other, self == other) {
            (true, _) => Ordering::Less,
            (_, true) => Ordering::Equal,
            _ => Ordering::Greater,
        })
    }
    #[inline(always)]
    fn lt(&self, other: &F) -> bool {
        math::less(self.0, other.0)
    }
    #[inline(always)]
    fn ge(&self, other: &F) -> bool {
        math::less_equal(other.0, self.0)
    }
}

impl F {
    pub const ZERO: F = F(0.0);

    #[inline(always)]
    fn bits(self) -> u64 {
        self.0.to_bits()
    }

    #[inline(always)]
    pub fn sqrt(self) -> F {
        F(math::sqrt(self.0))
    }

    /// 2^e, for -1022 to 1023
    pub const fn power(e: i32) -> F {
        F(f64::from_bits(((1023 + e) as u64) << 52))
    }

    /// m * 2^e, rounded. 0 if it is too small for that
    pub fn new(negative: bool, m: u64, e: i64) -> F {
        if m == 0 {
            return F::ZERO;
        }
        let zeros = m.leading_zeros();
        let m = m << zeros;
        let exponent = e - zeros as i64 + 63 + 1023;
        if exponent <= 0 {
            return F::ZERO;
        }
        // the highest bit isn't stored. if rounding makes one more, then it ends up in the
        // exponent, where it belongs
        let rounded = (m >> 11) + (m >> 10 & 1) - (1 << 52);
        F(f64::from_bits((((exponent as u64) << 52) + rounded) | (negative as u64) << 63))
    }
}

/// x + iy, both times 2^(512 * far)
#[derive(Clone, Copy, Debug)]
pub struct Wide {
    pub x: F,
    pub y: F,
    pub far: i32,
}

impl Wide {
    pub const ZERO: Wide = Wide { x: F::ZERO, y: F::ZERO, far: 0 };
    pub const ONE: Wide = Wide { x: F(1.0), y: F::ZERO, far: 0 };

    /// the larger one of x and y stays between 2^-256 and 2^256, so that two of them can be
    /// multiplied
    #[inline(always)]
    pub fn new(x: F, y: F, far: i32) -> Wide {
        let wide = Wide { x, y, far };
        let exponent = (x.bits() << 1).max(y.bits() << 1) >> 53;
        if exponent.wrapping_sub(1023 - 256) < 512 {
            return wide;
        }
        wide.moved(exponent)
    }

    #[cold]
    fn moved(self, exponent: u64) -> Wide {
        if exponent == 0 {
            return Wide::ZERO;
        }
        let (by, step) = if exponent < 1023 { (F::power(512), -1) } else { (F::power(-512), 1) };
        Wide::new(self.x * by, self.y * by, self.far + step)
    }

    /// at most as far away from 0 as this
    #[inline(always)]
    pub fn size(self) -> Bound {
        Bound::above((self.x * self.x + self.y * self.y).sqrt()).times_power(512 * self.far)
    }

    pub fn half(self) -> Wide {
        Wide::new(self.x * F(0.5), self.y * F(0.5), self.far)
    }

    /// both numbers the usual way. what is less than 2^-1022 becomes 0
    pub fn small(self) -> [F; 2] {
        match self.far {
            0 => [self.x, self.y],
            -1 => [self.x * F::power(-512), self.y * F::power(-512)],
            _ => [F::ZERO; 2],
        }
    }
}

impl Mul for Wide {
    type Output = Wide;
    #[inline(always)]
    fn mul(self, b: Wide) -> Wide {
        let x = self.x * b.x - self.y * b.y;
        let y = self.x * b.y + self.y * b.x;
        Wide::new(x, y, self.far + b.far)
    }
}

impl Add for Wide {
    type Output = Wide;
    #[inline(always)]
    fn add(self, b: Wide) -> Wide {
        if self.far != b.far {
            return add_far(self, b);
        }
        Wide::new(self.x + b.x, self.y + b.y, self.far)
    }
}

fn add_far(a: Wide, b: Wide) -> Wide {
    let (large, small) = if a.far > b.far { (a, b) } else { (b, a) };
    if large.x.bits() << 1 == 0 && large.y.bits() << 1 == 0 {
        return small;
    }
    if large.far - small.far > 1 {
        return large; // the other one is far below the last bit
    }
    let by = F::power(-512);
    Wide::new(large.x + small.x * by, large.y + small.y * by, large.far)
}

impl Sub for Wide {
    type Output = Wide;
    fn sub(self, b: Wide) -> Wide {
        self + Wide { x: -b.x, y: -b.y, far: b.far }
    }
}

/// m * 2^e, with 2^30 <= m < 2^31. it is never less than what it stands for: everything
/// here rounds up
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bound {
    e: i32,
    m: u32,
}

impl PartialOrd for Bound {
    #[inline(always)]
    fn partial_cmp(&self, other: &Bound) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Bound {
    #[inline(always)]
    fn cmp(&self, other: &Bound) -> Ordering {
        self.key().cmp(&other.key())
    }
}

/// exponents stay between these, and there is a lot of room to add some of them
const FAR: i32 = 1 << 28;

impl Bound {
    pub const ZERO: Bound = Bound { e: -FAR, m: 1 << 30 };
    pub const INFINITE: Bound = Bound { e: FAR, m: 1 << 30 };

    #[inline(always)]
    fn key(self) -> i64 {
        (self.e as i64) << 32 | self.m as i64
    }

    pub const fn power(e: i32) -> Bound {
        Bound { e: e - 30, m: 1 << 30 }
    }

    /// not less than f, which isn't negative
    #[inline(always)]
    pub fn above(f: F) -> Bound {
        let bits = f.bits();
        if bits < 1 << 52 {
            return if bits == 0 { Bound::ZERO } else { Bound::power(-1022) };
        }
        let m = (1 << 30 | (bits >> 22) as u32 & 0x3FFF_FFFF) + 1;
        let more = m >> 31;
        Bound { e: (bits >> 52) as i32 - 1023 - 30 + more as i32, m: m >> more }
    }

    /// as a usual number, and that isn't less either
    #[inline(always)]
    pub fn f(self) -> F {
        match self.e + 30 {
            ..-1022 => F::power(-1022),
            e @ ..1024 => F(f64::from_bits(((e + 1023) as u64) << 52 | (self.m as u64 & 0x3FFF_FFFF) << 22)),
            _ => F(f64::INFINITY),
        }
    }

    #[cfg(test)]
    pub fn log2(self) -> f64 {
        self.e as f64 + (self.m as f64).log2()
    }

    #[inline(always)]
    pub fn times_power(self, e: i32) -> Bound {
        Bound { e: self.e + e, m: self.m }
    }

    /// at least 1 / self
    pub fn inverse(self) -> Bound {
        Bound::new((1 << 61) / self.m as u64 + 1, -61 - self.e)
    }

    /// something between the two, about sqrt(self * other). this one isn't exact at all
    pub fn middle(self, other: Bound) -> Bound {
        Bound { e: (self.e + other.e) / 2, m: 1 << 30 }
    }

    /// m is at least 2^30 and less than 2^63
    #[inline(always)]
    fn new(m: u64, e: i32) -> Bound {
        let shift = 33 - m.leading_zeros();
        let m = (m + (1 << shift) - 1) >> shift;
        // rounding up can make it 2^31
        let more = (m >> 31) as u32;
        Bound { e: (e + (shift + more) as i32).clamp(-FAR, FAR), m: (m >> more) as u32 }
    }
}

impl Mul for Bound {
    type Output = Bound;
    #[inline(always)]
    fn mul(self, other: Bound) -> Bound {
        Bound::new(self.m as u64 * other.m as u64, self.e + other.e)
    }
}

impl Add for Bound {
    type Output = Bound;
    #[inline(always)]
    fn add(self, other: Bound) -> Bound {
        let (large, small) = if self.e >= other.e { (self, other) } else { (other, self) };
        let shift = (large.e - small.e).min(31);
        Bound::new(large.m as u64 + (small.m >> shift) as u64 + 1, large.e)
    }
}
