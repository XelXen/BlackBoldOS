// the same as what the compiler makes of it?

use rt::math;

#[test]
fn arithmetic_by_hand() {
    let samples = [
        0.0,
        -0.0,
        0.5,
        1.0,
        -1.0,
        1.5,
        -2.5,
        3.0,
        -7.0,
        1e10,
        0.1,
        4503599627370495.5,
        9007199254740993.0,
        -9.3e18,
        1e19,
        1e300,
        5e-324,
        f64::MAX,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NAN,
    ];
    let same = |a: f64, b: f64| a == b || a.is_nan() && b.is_nan();
    for a in samples {
        assert!(same(math::sqrt(a), a.sqrt()), "sqrt {a}");
        assert!(same(math::trunc(a), a.trunc()), "trunc {a}");
        assert!(same(math::floor(a), a.floor()), "floor {a}");
        assert!(same(math::abs(a), a.abs()), "abs {a}");
        assert!(same(math::negate(a), -a), "- {a}");
        assert_eq!(math::is_zero(a), a == 0.0, "zero {a}");
        for b in samples {
            assert!(same(math::add(a, b), a + b), "{a} + {b}");
            assert!(same(math::subtract(a, b), a - b), "{a} - {b}");
            assert!(same(math::multiply(a, b), a * b), "{a} * {b}");
            assert!(same(math::divide(a, b), a / b), "{a} / {b}");
            assert!(same(math::modulo(a, b), a % b), "{a} % {b}");
            assert_eq!(math::less(a, b), a < b, "{a} < {b}");
            assert_eq!(math::less_equal(a, b), a <= b, "{a} <= {b}");
            assert_eq!(math::equal(a, b), a == b, "{a} == {b}");
        }
    }
    for (n, int) in [
        (0.0, 0),
        (-0.0, 0),
        (1.9, 1),
        (-1.9, -1),
        (4503599627370495.5, 4503599627370495),
        (-9e18, -9e18 as i64),
    ] {
        assert_eq!(math::to_int(n), int, "{n}");
    }
    for n in [0, 1, -1, 9007199254740993, i64::MAX, i64::MIN] {
        assert_eq!(math::from_int(n), n as f64, "{n}");
    }
    assert_eq!(math::index(2.0, 3), Some(2));
    for n in [3.0, -1.0, 1.5, 1e300, -1e300, f64::NAN, f64::INFINITY] {
        assert_eq!(math::index(n, 3), None);
    }
}
