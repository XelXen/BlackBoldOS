//! Calculating with as many digits as it takes. This is slow, so only a few points are
//! calculated like that: one that all others are compared with, and those that 53 bits
//! can't decide.

use crate::number::{Bound, Wide, F};
use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::fmt::{Display, Formatter};
use rt::math;

/// a whole number of any size. two's complement, the lowest digit comes first
#[derive(Clone, Debug, PartialEq)]
pub struct Whole(Vec<u64>);

impl Whole {
    pub fn new(n: i64) -> Whole {
        Whole(vec![n as u64])
    }

    /// 0, or all bits set
    fn sign(&self) -> u64 {
        ((self.0[self.0.len() - 1] as i64) >> 63) as u64
    }

    fn digit(&self, i: usize) -> u64 {
        self.0.get(i).copied().unwrap_or(self.sign())
    }

    /// self * 2^by
    pub fn shifted(&self, by: usize) -> Whole {
        let (whole, bits) = (by / 64, by % 64);
        let digit = |i: usize| if i < whole { 0 } else { self.digit(i - whole) };
        let shifted = |i: usize| match (i, bits) {
            (_, 0) => digit(i),
            (0, _) => digit(0) << bits,
            _ => digit(i) << bits | digit(i - 1) >> (64 - bits),
        };
        Whole((0..self.0.len() + whole + 1).map(shifted).collect()).tidy()
    }

    /// self / 2^by, rounded down
    pub fn shifted_back(&self, by: usize) -> Whole {
        let (whole, bits) = (by / 64, by % 64);
        let shifted = |i: usize| match bits {
            0 => self.digit(i),
            _ => self.digit(i) >> bits | self.digit(i + 1) << (64 - bits),
        };
        Whole((whole..=self.0.len().max(whole)).map(shifted).collect()).tidy()
    }

    pub fn plus(&self, n: i64) -> Whole {
        self.sum(&Whole::new(n), 0)
    }

    pub fn minus(&self, other: &Whole) -> Whole {
        self.sum(other, u64::MAX)
    }

    /// flip is u64::MAX for a difference, else 0
    fn sum(&self, other: &Whole, flip: u64) -> Whole {
        let mut digits: Vec<u64> = (0..self.0.len().max(other.0.len()) + 1).map(|i| self.digit(i)).collect();
        let others: Vec<u64> = (0..digits.len()).map(|i| other.digit(i)).collect();
        add(&mut digits, &others, flip != 0);
        Whole(digits).tidy()
    }

    /// without digits in front that say nothing
    fn tidy(mut self) -> Whole {
        while let [.., low, high] = self.0[..] {
            if high != ((low as i64) >> 63) as u64 {
                break;
            }
            self.0.pop();
        }
        self
    }

    pub fn is_negative(&self) -> bool {
        self.sign() != 0
    }

    /// None if it is too large for that
    pub fn small(&self) -> Option<i64> {
        match self.0[..] {
            [n] => Some(n as i64),
            _ => None,
        }
    }
}

impl Display for Whole {
    fn fmt(&self, f: &mut Formatter) -> core::fmt::Result {
        const PART: u128 = 10u128.pow(19);
        let mut digits = self.0.clone();
        let negative = make_positive(&mut digits);
        let mut text = String::new();
        while digits.iter().any(|d| *d != 0) {
            let mut rest = 0;
            for d in digits.iter_mut().rev() {
                let n = rest << 64 | *d as u128;
                (*d, rest) = ((n / PART) as u64, n % PART);
            }
            text = format!("{rest:019}{text}");
        }
        let text = text.trim_start_matches('0');
        f.pad_integral(!negative, "", if text.is_empty() { "0" } else { text })
    }
}

/// a += b, or a -= b
#[inline(always)]
fn add(a: &mut [u64], b: &[u64], minus: bool) {
    let flip = if minus { u64::MAX } else { 0 };
    let mut carry = minus;
    for (a, b) in a.iter_mut().zip(b) {
        let (sum, more) = a.overflowing_add(b ^ flip);
        let (sum, even_more) = sum.overflowing_add(carry as u64);
        (*a, carry) = (sum, more | even_more);
    }
}

/// says if it was negative before
#[inline(always)]
fn make_positive(digits: &mut [u64]) -> bool {
    let negative = digits[digits.len() - 1] >> 63 != 0;
    if negative {
        let mut carry = true;
        for d in digits {
            (*d, carry) = (!*d).overflowing_add(carry as u64);
        }
    }
    negative
}

/// so many bits are in front of the point
const FRONT: usize = 8;

/// a * a. only the products that matter are calculated, less than 2^FRONT units of the last
/// digit are missing for every digit that there is
#[inline(always)]
fn square(a: &[u64], out: &mut [u64]) {
    let len = a.len();
    let (mut sum, mut last) = (0u128, 0);
    for k in len - 1..2 * len {
        // all pairs i + j = k. first those with i < j, they count twice
        let (mut pairs, mut over) = (0u128, 0u64);
        for i in k + 1 - len..k.div_ceil(2) {
            let (more, carry) = pairs.overflowing_add(a[i] as u128 * a[k - i] as u128);
            (pairs, over) = (more, over + carry as u64);
        }
        over = over << 1 | (pairs >> 127) as u64;
        pairs <<= 1;
        if k % 2 == 0 {
            let (more, carry) = pairs.overflowing_add(a[k / 2] as u128 * a[k / 2] as u128);
            (pairs, over) = (more, over + carry as u64);
        }
        let (more, carry) = pairs.overflowing_add(sum);
        let digit = more as u64;
        if k >= len {
            out[k - len] = digit << FRONT | last >> (64 - FRONT);
        }
        last = digit;
        sum = more >> 64 | ((over + carry as u64) as u128) << 64;
    }
}

/// the same with a length that the compiler knows, and without `<< FRONT`. the first number is
/// the digit before the others
#[inline(always)]
fn fast_square<const N: usize>(a: &[u64; N]) -> (u64, [u64; N]) {
    let (mut first, mut out) = (0, [0; N]);
    let mut sum = 0u128;
    for k in N - 1..2 * N {
        let (mut pairs, mut over) = (0u128, 0u64);
        for i in k + 1 - N..k.div_ceil(2) {
            let (more, carry) = pairs.overflowing_add(a[i] as u128 * a[k - i] as u128);
            (pairs, over) = (more, over + carry as u64);
        }
        over = over << 1 | (pairs >> 127) as u64;
        pairs <<= 1;
        if k % 2 == 0 {
            let (more, carry) = pairs.overflowing_add(a[k / 2] as u128 * a[k / 2] as u128);
            (pairs, over) = (more, over + carry as u64);
        }
        let (more, carry) = pairs.overflowing_add(sum);
        if k < N {
            first = more as u64;
        } else {
            out[k - N] = more as u64;
        }
        sum = more >> 64 | ((over + carry as u64) as u128) << 64;
    }
    (first, out)
}

/// a + b, a - b if flip is u64::MAX
#[inline(always)]
fn fast_add<const N: usize>(a: &[u64; N], b: &[u64; N], flip: u64, mut carry: bool) -> [u64; N] {
    let mut sum = [0; N];
    for i in 0..N {
        let (more, one) = a[i].overflowing_add(b[i] ^ flip);
        let (more, two) = more.overflowing_add(carry as u64);
        (sum[i], carry) = (more, one | two);
    }
    sum
}

/// the first 64 bits that aren't 0, times 2^e if there are `front` bits in front of the point
fn head(digits: &[u64], front: usize) -> (u64, i64) {
    let Some(i) = digits.iter().rposition(|d| *d != 0) else { return (0, 0) };
    let zeros = digits[i].leading_zeros();
    let next = if i > 0 { digits[i - 1] } else { 0 };
    let bits = if zeros == 0 { digits[i] } else { digits[i] << zeros | next >> (64 - zeros) };
    (bits, front as i64 - 64 * (digits.len() - i) as i64 - zeros as i64)
}

/// where is it?
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Place {
    /// |z| < 2
    Inside,
    Out,
    /// there are not enough digits to say that
    Unsure,
}

/// z -> z * z + c, starting with c itself
pub struct Exact {
    /// `len` digits each: c, the absolute values of z, and room for three squares
    digits: Vec<u64>,
    len: usize,
    negative: [bool; 2],
    /// how wrong a round is, and how wrong z can be until now
    noise: Bound,
    pub(crate) wrong: Bound,
    /// nothing is ever rounded, because there is nothing behind the point. only then can |z|
    /// be exactly 2: every round doubles the number of digits behind the point, so |z|^2
    /// can't be a whole number if there are any. for all others enough bits will tell
    whole: bool,
}

impl Exact {
    /// c is times 2^-e. it calculates with `bits` bits behind the point, or a few more
    pub fn new(c: &[Whole; 2], e: usize, bits: usize) -> Exact {
        let len = (bits.max(e) + FRONT).div_ceil(64).max(2);
        let mut digits = Vec::with_capacity(7 * len);
        for c in c {
            let c = c.shifted(64 * len - FRONT - e);
            digits.extend((0..len).map(|i| c.digit(i)));
        }
        digits.extend_from_within(..);
        digits.resize(7 * len, 0);
        let negative = [2, 3].map(|i| make_positive(&mut digits[i * len..(i + 1) * len]));
        let whole = digits[..2 * len]
            .chunks(len)
            .all(|c| c[..len - 1].iter().all(|d| *d == 0) && c[len - 1] << FRONT == 0);
        // three squares, each of them wrong by less than `len` * 2^FRONT units
        let units = usize::BITS - len.leading_zeros() + FRONT as u32 + 2;
        let noise = if whole { Bound::ZERO } else { Bound::power(units as i32 - (64 * len - FRONT) as i32) };
        Exact { digits, len, negative, noise, wrong: Bound::ZERO, whole }
    }

    /// behind the point
    pub fn bits(&self) -> usize {
        64 * self.len - FRONT
    }

    pub fn noise(&self) -> Bound {
        self.noise
    }

    /// z times 2^bits()
    #[cfg(test)]
    pub fn z(&self) -> [Whole; 2] {
        let whole = |i: usize| Whole(self.digits[i * self.len..(i + 1) * self.len].to_vec());
        let signed = |n: Whole, negative| if negative { Whole::new(0).minus(&n) } else { n };
        [signed(whole(2), self.negative[0]), signed(whole(3), self.negative[1])]
    }

    /// 2 * z in 53 bits
    pub fn twice(&self) -> Wide {
        let [x, y] = [2, 3].map(|i| head(&self.digits[i * self.len..(i + 1) * self.len], FRONT + 1));
        let highest = [x, y].iter().filter(|(m, _)| *m != 0).map(|(_, e)| *e + 63).max().unwrap_or(0);
        let far = (highest + 256).div_euclid(512);
        let [x, y] =
            [(x, self.negative[0]), (y, self.negative[1])].map(|((m, e), n)| F::new(n, m, e - 512 * far));
        Wide { x, y, far: far as i32 }
    }

    /// up to `most` rounds in one go, but only as long as that is easy: z is certainly inside,
    /// and |z|^2 isn't less than `low`. `each` gets 2 * z before every round. returns how many
    /// rounds it did, and that can be none at all
    pub fn run(&mut self, most: u32, low: Bound, each: impl FnMut([F; 2])) -> u32 {
        match self.len {
            _ if self.whole => 0,
            2 => self.run_of::<2>(most, low, each),
            3 => self.run_of::<3>(most, low, each),
            4 => self.run_of::<4>(most, low, each),
            5 => self.run_of::<5>(most, low, each),
            6 => self.run_of::<6>(most, low, each),
            7 => self.run_of::<7>(most, low, each),
            8 => self.run_of::<8>(most, low, each),
            _ => 0,
        }
    }

    #[inline(never)]
    fn run_of<const N: usize>(&mut self, most: u32, low: Bound, mut each: impl FnMut([F; 2])) -> u32 {
        // the first digit of a square has so many bits behind the point
        const BITS: i32 = 64 - 2 * FRONT as i32;
        // if z can be wrong by more than 2^-EASY, somebody has to look at it more closely
        const EASY: i32 = 52;
        let part = |i: usize| core::array::from_fn(|k| self.digits[i * N + k]);
        let (cx, cy, mut x, mut y): ([u64; N], [u64; N], [u64; N], [u64; N]) =
            (part(0), part(1), part(2), part(3));
        let [mut x_negative, mut y_negative] = self.negative;
        let mut wrong = self.wrong.times_power(EASY).f();
        let noise = self.noise.times_power(EASY).f();
        let low = math::to_int(low.times_power(BITS).f().0).max(1 << 8) as u64;
        let mut done = 0;
        while done < most && wrong < F(1.0) {
            let (xx, yy) = (fast_square(&x), fast_square(&y));
            let size = xx.1[N - 1] + yy.1[N - 1];
            if size < low || size > (4 << BITS) - 8 {
                break;
            }
            let twice = |a: &[u64; N], negative: bool| {
                let large = F(math::from_int(a[N - 1] as i64)) * F::power(FRONT as i32 - 63);
                let small = F(math::from_int((a[N - 2] >> 1) as i64)) * F::power(FRONT as i32 - 126);
                let sum = large + small;
                if negative {
                    -sum
                } else {
                    sum
                }
            };
            each([twice(&x, x_negative), twice(&y, y_negative)]);
            // 2 * |z| + wrong is less than this
            let grow = F(math::from_int(size as i64 + 3)).sqrt() * F::power(1 - BITS / 2);
            wrong = wrong * grow + noise;
            // 2xy = (x + y)^2 - x^2 - y^2
            let both = fast_square(&fast_add(&x, &y, 0, false));
            let minus = |a: &(u64, [u64; N]), b: &(u64, [u64; N])| {
                let (first, borrow) = a.0.overflowing_sub(b.0);
                (first, fast_add(&a.1, &b.1, u64::MAX, !borrow))
            };
            let shifted = |a: &(u64, [u64; N])| -> [u64; N] {
                core::array::from_fn(|i| {
                    a.1[i] << FRONT | (if i == 0 { a.0 } else { a.1[i - 1] }) >> (64 - FRONT)
                })
            };
            let xy = shifted(&minus(&minus(&both, &xx), &yy));
            let flip = if x_negative != y_negative { u64::MAX } else { 0 };
            y = fast_add(&cy, &xy, flip, flip != 0);
            x = fast_add(&cx, &shifted(&minus(&xx, &yy)), 0, false);
            let positive = |a: &[u64; N]| {
                let flip = ((a[N - 1] as i64) >> 63) as u64;
                (fast_add(&[0; N], a, flip, flip != 0), flip != 0)
            };
            ((x, x_negative), (y, y_negative)) = (positive(&x), positive(&y));
            done += 1;
        }
        self.digits[2 * N..3 * N].copy_from_slice(&x);
        self.digits[3 * N..4 * N].copy_from_slice(&y);
        self.negative = [x_negative, y_negative];
        self.wrong = Bound::above(wrong).times_power(-EASY);
        done
    }

    /// the next z. says where the last one was
    pub fn round(&mut self) -> Place {
        // with a length that it knows, the compiler can do a lot better
        match self.len {
            2 => self.round_of(2),
            3 => self.round_of(3),
            4 => self.round_of(4),
            5 => self.round_of(5),
            6 => self.round_of(6),
            len => self.round_of(len),
        }
    }

    #[inline(always)]
    fn round_of(&mut self, len: usize) -> Place {
        let digits = &mut self.digits[..7 * len];
        let (cx, digits) = digits.split_at_mut(len);
        let (cy, digits) = digits.split_at_mut(len);
        let (x, digits) = digits.split_at_mut(len);
        let (y, digits) = digits.split_at_mut(len);
        let (xx, digits) = digits.split_at_mut(len);
        let (yy, both) = digits.split_at_mut(len);
        square(x, xx);
        square(y, yy);
        // |z|^2 - 4, without the digits that come after the first one. those are less than 2
        let size = xx[len - 1] + yy[len - 1];
        let over = size as i64 - (4 << (64 - FRONT));
        let slack = self.wrong.times_power(3) + self.noise;
        let mut place = if over < 0 { Place::Inside } else { Place::Out };
        if over.unsigned_abs() < 4 || slack > Bound::power(FRONT as i32 - 64) {
            place = close_call(xx, yy, slack, self.whole);
        }
        if place == Place::Out {
            return place;
        }
        let size = F(math::from_int(size as i64 + 2)) * F::power(FRONT as i32 - 64);
        let twice = Bound::above(size.sqrt()).times_power(1);
        self.wrong = self.wrong * (twice + self.wrong) + self.noise;
        // 2xy = (x + y)^2 - x^2 - y^2
        add(x, y, false);
        square(x, both);
        add(both, xx, true);
        add(both, yy, true);
        y.copy_from_slice(cy);
        add(y, both, self.negative[0] != self.negative[1]);
        add(xx, yy, true);
        x.copy_from_slice(cx);
        add(x, xx, false);
        self.negative = [make_positive(x), make_positive(y)];
        place
    }
}

/// is x^2 + y^2 more than 4, if it can be wrong by `slack`?
#[cold]
fn close_call(xx: &[u64], yy: &[u64], slack: Bound, whole: bool) -> Place {
    let mut over = xx.to_vec();
    add(&mut over, yy, false);
    let top = over.len() - 1;
    over[top] = over[top].wrapping_sub(4 << (64 - FRONT));
    let inside = make_positive(&mut over);
    let (m, e) = head(&over, FRONT);
    let size = Wide { x: F::new(false, m, 0), y: F::ZERO, far: 0 }.size().times_power(e as i32);
    match inside {
        _ if !whole && size <= slack.times_power(1) => Place::Unsure,
        true => Place::Inside,
        false => Place::Out,
    }
}
