//! Arithmetic. Code for BlackBoldOS is compiled without floating point registers,
//! because the kernel must not touch them. Programs may, so this does it by hand:
//! about ten times faster than what the compiler would come up with.

#[cfg(target_arch = "x86_64")]
mod by_hand {
    use core::arch::asm;

    macro_rules! two {
        ($($name:ident $instruction:literal)*) => {$(
            #[inline(always)]
            pub fn $name(a: f64, b: f64) -> f64 {
                let mut bits = a.to_bits();
                unsafe {
                    asm!(
                        "movq xmm0, {a}",
                        "movq xmm1, {b}",
                        $instruction,
                        "movq {a}, xmm0",
                        a = inout(reg) bits,
                        b = in(reg) b.to_bits(),
                        out("xmm0") _,
                        out("xmm1") _,
                        options(pure, nomem, nostack, preserves_flags)
                    )
                };
                f64::from_bits(bits)
            }
        )*};
    }

    two! {
        add "addsd xmm0, xmm1"
        subtract "subsd xmm0, xmm1"
        multiply "mulsd xmm0, xmm1"
        divide "divsd xmm0, xmm1"
        root_of_second "sqrtsd xmm0, xmm1"
        // all bits set if it is true
        less_mask "cmpltsd xmm0, xmm1"
        less_equal_mask "cmplesd xmm0, xmm1"
        equal_mask "cmpeqsd xmm0, xmm1"
    }

    pub fn less(a: f64, b: f64) -> bool {
        less_mask(a, b).to_bits() != 0
    }

    pub fn less_equal(a: f64, b: f64) -> bool {
        less_equal_mask(a, b).to_bits() != 0
    }

    pub fn equal(a: f64, b: f64) -> bool {
        equal_mask(a, b).to_bits() != 0
    }

    pub fn sqrt(n: f64) -> f64 {
        root_of_second(0.0, n)
    }

    /// without what comes after the point. i64::MIN if it doesn't fit
    pub fn to_int(n: f64) -> i64 {
        let mut bits = n.to_bits();
        unsafe {
            asm!("movq xmm0, {0}", "cvttsd2si {0}, xmm0", inout(reg) bits, out("xmm0") _,
                options(pure, nomem, nostack, preserves_flags))
        };
        bits as i64
    }

    pub fn from_int(n: i64) -> f64 {
        let mut bits = n as u64;
        unsafe {
            asm!("xorps xmm0, xmm0", "cvtsi2sd xmm0, {0}", "movq {0}, xmm0", inout(reg) bits, out("xmm0") _,
                options(pure, nomem, nostack, preserves_flags))
        };
        f64::from_bits(bits)
    }
}

/// only for tests on other computers
#[cfg(not(target_arch = "x86_64"))]
mod by_hand {
    extern crate std;

    pub fn add(a: f64, b: f64) -> f64 {
        a + b
    }
    pub fn subtract(a: f64, b: f64) -> f64 {
        a - b
    }
    pub fn multiply(a: f64, b: f64) -> f64 {
        a * b
    }
    pub fn divide(a: f64, b: f64) -> f64 {
        a / b
    }
    pub fn less(a: f64, b: f64) -> bool {
        a < b
    }
    pub fn less_equal(a: f64, b: f64) -> bool {
        a <= b
    }
    pub fn equal(a: f64, b: f64) -> bool {
        a == b
    }
    pub fn sqrt(n: f64) -> f64 {
        n.sqrt()
    }
    pub fn to_int(n: f64) -> i64 {
        n as i64
    }
    pub fn from_int(n: i64) -> f64 {
        n as f64
    }
}

pub use by_hand::*;

const SIGN: u64 = 1 << 63;

pub fn negate(n: f64) -> f64 {
    f64::from_bits(n.to_bits() ^ SIGN)
}

pub fn abs(n: f64) -> f64 {
    f64::from_bits(n.to_bits() & !SIGN)
}

pub fn is_zero(n: f64) -> bool {
    n.to_bits() << 1 == 0
}

/// without what comes after the point
pub fn trunc(n: f64) -> f64 {
    let exponent = (n.to_bits() >> 52 & 0x7FF) as i32 - 1023;
    match exponent {
        52.. => n, // too large to have anything there, or not a number at all
        ..0 => f64::from_bits(n.to_bits() & SIGN),
        _ => f64::from_bits(n.to_bits() & !(u64::MAX >> (12 + exponent))),
    }
}

pub fn floor(n: f64) -> f64 {
    let whole = trunc(n);
    if less(n, whole) {
        subtract(whole, 1.0)
    } else {
        whole
    }
}

/// a position in something that is `len` long, None if it isn't one
pub fn index(n: f64, len: usize) -> Option<usize> {
    let i = to_int(n);
    (i >= 0 && (i as u64) < len as u64 && equal(from_int(i), n)).then_some(i as usize)
}

/// the rest of a division, it has the sign of `a`
pub fn modulo(a: f64, b: f64) -> f64 {
    let (whole_a, whole_b) = (to_int(a), to_int(b));
    let fits = |whole: i64, n| whole != i64::MIN && equal(from_int(whole), n);
    if whole_b != 0 && fits(whole_a, a) && fits(whole_b, b) {
        return from_int(whole_a % whole_b); // the usual case, and much faster
    }
    a % b
}
