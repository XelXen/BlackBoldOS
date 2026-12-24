//! The two loops that everybody waits for. They do round after round for two points at once,
//! as long as it is easy to say that both are still inside.
//!
//! Rounding makes a result wrong by one part in 2^53, so for every point there is a second
//! number that says how wrong it can be at most. It grows with each round: a point that is
//! wrong by e is wrong by e * (2 * |z| + e) after z * z, and rounding comes on top. That
//! number is rounded too, and it has room for that: what a round adds to it is a third more
//! than it has to be, and a million rounds take away less than one part in 2^29.

use crate::number::F;
use crate::path::Stop;

/// two points, and what the loops have to know about them
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug)]
pub struct Pair {
    pub x: [F; 2],
    pub y: [F; 2],
    /// (x, y) is wrong by this much at most
    pub wrong: [F; 2],
    /// what comes on top in every round
    pub add_x: [F; 2],
    pub add_y: [F; 2],
    pub noise: [F; 2],
    /// stop if |z|^2 is less than this after a round
    pub low: [F; 2],
}

pub const EMPTY: Pair = Pair {
    x: [F::ZERO; 2],
    y: [F::ZERO; 2],
    wrong: [F::ZERO; 2],
    add_x: [F::ZERO; 2],
    add_y: [F::ZERO; 2],
    noise: [F::ZERO; 2],
    low: [F::ZERO; 2],
};

/// rounding in one round of `plain`: less than 21 * 2^-53
pub const PLAIN_NOISE: F = F::power(-48);
/// rounding in one round of `near`: less than 9 * 2^-53 parts of the new distance
const NEAR_NOISE: F = F::power(-49);
/// `near` is for distances below this
pub const NEAR: F = F::power(NEAR_E);
pub const NEAR_E: i32 = -5;
pub const RESTART_E: i32 = -6;

#[repr(C, align(16))]
struct Constants {
    positive: [u64; 2],
    /// a bit less than 2 and 4, so that rounding doesn't matter
    two: [F; 2],
    four: [F; 2],
    near_noise: [F; 2],
    near: [F; 2],
}

const ALMOST: f64 = 1.0 - 1.0 / (1u64 << 28) as f64;

static CONSTANTS: Constants = Constants {
    positive: [u64::MAX >> 1; 2],
    two: [F(2.0 * ALMOST); 2],
    four: [F(4.0 * ALMOST); 2],
    near_noise: [NEAR_NOISE; 2],
    near: [NEAR; 2],
};

/// z -> z * z + c. returns how many rounds it did, and a bit for each point that can go on
#[cfg(target_arch = "x86_64")]
pub fn plain(pair: &mut Pair, rounds: u32) -> (u32, u32) {
    let (mut left, mut fine) = (rounds, 3);
    if rounds > 0 {
        unsafe {
            core::arch::asm!(
                "movapd xmm0, [{p}]",
                "movapd xmm1, [{p} + 16]",
                "movapd xmm2, [{p} + 32]",
                "movapd xmm8, [{p} + 48]",
                "movapd xmm9, [{p} + 64]",
                "movapd xmm10, [{p} + 80]",
                "movapd xmm11, [{p} + 96]",
                "movapd xmm12, [{k} + 16]",
                // the start may be as low as it wants
                "movapd xmm3, xmm0",
                "mulpd xmm3, xmm3",
                "movapd xmm4, xmm1",
                "mulpd xmm4, xmm4",
                "movapd xmm5, xmm3",
                "addpd xmm5, xmm4",
                "xorpd xmm6, xmm6",
                "cmpeqpd xmm6, xmm6",
                "jmp 4f",
                "2:",
                // xx, yy and |z|^2
                "movapd xmm3, xmm0",
                "mulpd xmm3, xmm3",
                "movapd xmm4, xmm1",
                "mulpd xmm4, xmm4",
                "movapd xmm5, xmm3",
                "addpd xmm5, xmm4",
                // low <= |z|^2 and |z| + wrong < 2
                "movapd xmm6, xmm11",
                "cmplepd xmm6, xmm5",
                "4:",
                "sqrtpd xmm5, xmm5",
                "addpd xmm5, xmm2",
                "movapd xmm7, xmm5",
                "cmpltpd xmm7, xmm12",
                "andpd xmm7, xmm6",
                "movmskpd {fine:e}, xmm7",
                "cmp {fine:e}, 3",
                "jne 3f",
                // wrong * 2 * (|z| + wrong) + noise
                "addpd xmm5, xmm5",
                "mulpd xmm2, xmm5",
                "addpd xmm2, xmm10",
                // 2xy + cy and xx - yy + cx
                "mulpd xmm1, xmm0",
                "addpd xmm1, xmm1",
                "addpd xmm1, xmm9",
                "subpd xmm3, xmm4",
                "addpd xmm3, xmm8",
                "movapd xmm0, xmm3",
                "sub {left:e}, 1",
                "jnz 2b",
                "3:",
                "movapd [{p}], xmm0",
                "movapd [{p} + 16], xmm1",
                "movapd [{p} + 32], xmm2",
                p = in(reg) pair,
                k = in(reg) &CONSTANTS,
                left = inout(reg) left,
                fine = inout(reg) fine,
                out("xmm0") _, out("xmm1") _, out("xmm2") _, out("xmm3") _, out("xmm4") _,
                out("xmm5") _, out("xmm6") _, out("xmm7") _, out("xmm8") _, out("xmm9") _,
                out("xmm10") _, out("xmm11") _, out("xmm12") _,
                options(nostack)
            )
        };
    }
    (rounds - left, fine)
}

/// d -> d * (2 * z + d) + delta, each point along its own `stops`
#[cfg(target_arch = "x86_64")]
pub fn near(pair: &mut Pair, stops: [&[Stop]; 2]) -> (u32, u32) {
    let rounds = stops[0].len().min(stops[1].len());
    let (mut left, mut fine) = (rounds, 3);
    if rounds > 0 {
        unsafe {
            core::arch::asm!(
                "movapd xmm0, [{p}]",
                "movapd xmm1, [{p} + 16]",
                "movapd xmm2, [{p} + 32]",
                "movapd xmm9, [{p} + 48]",
                "movapd xmm10, [{p} + 64]",
                "movapd xmm11, [{p} + 80]",
                "movapd xmm12, [{k}]",
                "movapd xmm13, [{k} + 32]",
                "movapd xmm14, [{k} + 48]",
                "movapd xmm15, [{k} + 64]",
                // |dx| + |dy|
                "movapd xmm8, xmm0",
                "andpd xmm8, xmm12",
                "movapd xmm7, xmm1",
                "andpd xmm7, xmm12",
                "addpd xmm8, xmm7",
                "2:",
                // s = 2 * z + d
                "movapd xmm3, [{a}]",
                "movapd xmm4, [{b}]",
                "movapd xmm5, xmm3",
                "unpcklpd xmm3, xmm4",
                "unpckhpd xmm5, xmm4",
                "addpd xmm3, xmm0",
                "addpd xmm5, xmm1",
                // the point itself is at z + d, twice that is s + d. |2 * (z + d)|^2
                "movapd xmm4, xmm3",
                "addpd xmm4, xmm0",
                "mulpd xmm4, xmm4",
                "movapd xmm6, xmm5",
                "addpd xmm6, xmm1",
                "mulpd xmm6, xmm6",
                "addpd xmm4, xmm6",
                // |d| < NEAR and |d| < |z + d|
                "movapd xmm6, xmm8",
                "addpd xmm6, xmm8",
                "mulpd xmm6, xmm6",
                "cmpltpd xmm6, xmm4",
                "cmpltpd xmm8, xmm15",
                "andpd xmm8, xmm6",
                // and 2 * (|z + d| + wrong) < 4
                "sqrtpd xmm4, xmm4",
                "movapd xmm7, xmm2",
                "addpd xmm7, xmm7",
                "addpd xmm4, xmm7",
                "movapd xmm7, xmm4",
                "cmpltpd xmm7, xmm13",
                "andpd xmm8, xmm7",
                "movmskpd {fine:e}, xmm8",
                "cmp {fine:e}, 3",
                "jne 3f",
                // d * s + delta
                "movapd xmm6, xmm3",
                "mulpd xmm6, xmm0",
                "movapd xmm7, xmm5",
                "mulpd xmm7, xmm1",
                "mulpd xmm3, xmm1",
                "mulpd xmm5, xmm0",
                "addpd xmm3, xmm5",
                "addpd xmm3, xmm10",
                "movapd xmm1, xmm3",
                "subpd xmm6, xmm7",
                "addpd xmm6, xmm9",
                "movapd xmm0, xmm6",
                // how far away is it now?
                "andpd xmm3, xmm12",
                "andpd xmm6, xmm12",
                "addpd xmm3, xmm6",
                "movapd xmm8, xmm3",
                // how wrong is it now?
                "mulpd xmm2, xmm4",
                "mulpd xmm3, xmm14",
                "addpd xmm2, xmm3",
                "addpd xmm2, xmm11",
                "add {a}, 16",
                "add {b}, 16",
                "sub {left}, 1",
                "jnz 2b",
                "3:",
                "movapd [{p}], xmm0",
                "movapd [{p} + 16], xmm1",
                "movapd [{p} + 32], xmm2",
                p = in(reg) pair,
                k = in(reg) &CONSTANTS,
                a = inout(reg) stops[0].as_ptr() => _,
                b = inout(reg) stops[1].as_ptr() => _,
                left = inout(reg) left,
                fine = inout(reg) fine,
                out("xmm0") _, out("xmm1") _, out("xmm2") _, out("xmm3") _, out("xmm4") _,
                out("xmm5") _, out("xmm6") _, out("xmm7") _, out("xmm8") _, out("xmm9") _,
                out("xmm10") _, out("xmm11") _, out("xmm12") _, out("xmm13") _,
                out("xmm14") _, out("xmm15") _,
                options(nostack)
            )
        };
    }
    ((rounds - left) as u32, fine)
}

/// the same without assembler, to compare them, and for tests on other computers
#[cfg(any(test, not(target_arch = "x86_64")))]
pub mod slow {
    use super::*;

    pub fn plain(pair: &mut Pair, rounds: u32) -> (u32, u32) {
        for done in 0..rounds {
            let mut next = *pair;
            let mut fine = 0;
            for i in 0..2 {
                let (x, y, wrong) = (pair.x[i], pair.y[i], pair.wrong[i]);
                let (xx, yy) = (x * x, y * y);
                let size = xx + yy;
                let reach = size.sqrt() + wrong;
                let is_low = done > 0 && size < pair.low[i];
                fine |= ((!is_low && reach < CONSTANTS.two[i]) as u32) << i;
                next.wrong[i] = wrong * (reach + reach) + pair.noise[i];
                next.y[i] = y * x + y * x + pair.add_y[i];
                next.x[i] = xx - yy + pair.add_x[i];
            }
            if fine != 3 {
                return (done, fine);
            }
            *pair = next;
        }
        (rounds, 3)
    }

    pub fn near(pair: &mut Pair, stops: [&[Stop]; 2]) -> (u32, u32) {
        let size = |x: F, y: F| F(x.0.abs()) + F(y.0.abs());
        for (done, (a, b)) in stops[0].iter().zip(stops[1]).enumerate() {
            let mut next = *pair;
            let mut fine = 0;
            for (i, stop) in [a, b].into_iter().enumerate() {
                let (x, y, wrong) = (pair.x[i], pair.y[i], pair.wrong[i]);
                let (sx, sy) = (stop.x + x, stop.y + y);
                let twice = (sx + x) * (sx + x) + (sy + y) * (sy + y);
                let reach = twice.sqrt() + (wrong + wrong);
                let far = size(x, y) + size(x, y);
                let is_fine = size(x, y) < NEAR && far * far < twice && reach < CONSTANTS.four[i];
                fine |= (is_fine as u32) << i;
                next.y[i] = sx * y + sy * x + pair.add_y[i];
                next.x[i] = sx * x - sy * y + pair.add_x[i];
                next.wrong[i] = wrong * reach + size(next.y[i], next.x[i]) * NEAR_NOISE + pair.noise[i];
            }
            if fine != 3 {
                return (done as u32, fine);
            }
            *pair = next;
        }
        (stops[0].len().min(stops[1].len()) as u32, 3)
    }
}

#[cfg(not(target_arch = "x86_64"))]
pub use slow::{near, plain};
