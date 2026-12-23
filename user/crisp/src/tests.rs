//! The cases that all versions of crisp have to pass, plus what can only be tested
//! from the inside

use crate::ast::Globals;
use crate::object::show_number;
use crate::{parse, Interp, Stop, Value, World};
use std::boxed::Box;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::format;
use std::rc::Rc;
use std::string::{String, ToString};
use std::vec::Vec;

/// a world that is made of memory
#[derive(Clone, Default)]
struct Fake {
    printed: Rc<RefCell<Vec<u8>>>,
    lines: VecDeque<String>,
    random: u64,
}

impl World for Fake {
    fn print(&mut self, text: &[u8]) {
        self.printed.borrow_mut().extend(text);
    }
    fn input(&mut self) -> Option<Vec<u8>> {
        self.lines.pop_front().map(String::into_bytes)
    }
    fn read(&mut self, _: &str) -> Option<Vec<u8>> {
        None
    }
    fn write(&mut self, _: &str, _: &[u8]) -> bool {
        false
    }
    fn args(&mut self) -> Vec<Vec<u8>> {
        Vec::new()
    }
    fn clock(&mut self) -> i64 {
        1_700_000_000_123
    }
    fn sleep(&mut self, _: u64) {}
    fn random(&mut self) -> u64 {
        self.random = self.random.wrapping_sub(1 << 40); // starts with the largest ones
        self.random
    }
    fn interrupted(&mut self) -> bool {
        false
    }
}

/// what `crisp file` would print
fn output(source: &str, lines: &[&str]) -> String {
    let world = Fake { lines: lines.iter().map(|l| l.to_string()).collect(), ..Fake::default() };
    let mut out = match parse(source.as_bytes(), &mut Globals::default()) {
        Err(e) => return format!("parse error: {e}\n"),
        Ok(program) => match Interp::new(Box::new(world.clone())).run(&program) {
            Err(Stop::Error(e)) => format!("{e}\n"),
            _ => String::new(),
        },
    };
    out.insert_str(0, &String::from_utf8_lossy(&world.printed.borrow()));
    out
}

/// programs have a stack of 256 MiB, tests only 2
fn with_large_stack(test: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new().stack_size(256 << 20).spawn(test).unwrap().join().unwrap();
}

#[test]
fn language() {
    with_large_stack(|| {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/crisp");
        let (mut count, mut failed) = (0, 0);
        for file in std::fs::read_dir(dir).unwrap() {
            let file = file.unwrap().path();
            if file.extension().is_none_or(|e| e != "txt") {
                continue;
            }
            let text = std::fs::read_to_string(&file).unwrap();
            for case in format!("\n{text}").split("\n=== ").skip(1) {
                let (title, mut rest) = case.split_once('\n').unwrap();
                let mut lines = Vec::new();
                while let Some(line) = rest.strip_prefix("<<< ") {
                    let (line, after) = line.split_once('\n').unwrap();
                    lines.push(line);
                    rest = after;
                }
                let (source, want) = rest.split_once("\n---\n").expect(title);
                let want = format!("{}\n", want.strip_suffix('\n').unwrap_or(want));
                let got = output(source, &lines);
                count += 1;
                if got != want {
                    failed += 1;
                    std::println!("{}, {title}\n--- want\n{want}--- got\n{got}", file.display());
                }
            }
        }
        assert!(failed == 0, "{failed} of {count} failed");
        assert!(count >= 109, "only {count} cases found");
    });
}

/// what is on every new disk. some wait for input or never end, so nobody runs them here
#[test]
fn examples() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../rootfs/home/examples");
    for file in std::fs::read_dir(dir).unwrap() {
        let file = file.unwrap().path();
        if file.extension().is_some_and(|e| e == "crisp") {
            let source = std::fs::read(&file).unwrap();
            assert!(parse(&source, &mut Globals::default()).is_ok(), "{}", file.display());
        }
    }
}

#[test]
fn unexpected_characters() {
    // the same as in go
    for (c, shown) in [
        ("@", "@"),
        ("é", "é"),
        ("\u{1F600}", "\u{1F600}"),
        ("\\", "\\\\"),
        ("'", "'"),
        ("\x01", "\\x01"),
        ("\x0C", "\\f"),
        ("\x7F", "\\x7f"),
        ("\u{A0}", "\\u00a0"),
        ("\u{200B}", "\\u200b"),
        ("\u{FEFF}", "\\ufeff"),
    ] {
        let want =
            format!("parse error: line 2: expected an expression, got unexpected character \"{shown}\"\n");
        assert_eq!(output(&format!("\n{c}"), &[]), want);
    }
}

#[test]
fn numbers() {
    for (n, text) in [
        (0.0, "0"),
        (-0.0, "0"),
        (1e6, "1000000"),
        (-1234.5, "-1234.5"),
        (0.1 + 0.2, "0.30000000000000004"),
        (1e-6, "0.000001"),
        (9.9e-7, "9.9e-07"),
        (-1e-10, "-1e-10"),
        (123456789012345680000.0, "123456789012345680000"),
        (1e21, "1e+21"),
        (-1.5e300, "-1.5e+300"),
        (5e-324, "5e-324"),
        (9007199254740991.0, "9007199254740991"),
        (9007199254740993.0, "9007199254740992"),
        (1e18, "1000000000000000000"),
        // in the middle: the even one, unless it is too far away
        (1e15 + 0.25, "1000000000000000.2"),
        (1e15 + 0.75, "1000000000000000.8"),
        (1.0 / (1 << 24) as f64, "5.960464477539063e-08"),
        (f64::INFINITY, "+Inf"),
        (f64::NEG_INFINITY, "-Inf"),
        (f64::NAN, "NaN"),
    ] {
        assert_eq!(show_number(n), text);
    }
}

#[test]
fn arithmetic_by_hand() {
    use crate::math;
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
    assert_eq!(math::index(2.0, 3), Some(2));
    for n in [3.0, -1.0, 1.5, 1e300, -1e300, f64::NAN, f64::INFINITY] {
        assert_eq!(math::index(n, 3), None);
    }
}

/// runs a program and gives the interpreter, to look at what is left
fn run(source: &str) -> Interp {
    let program = parse(source.as_bytes(), &mut Globals::default()).unwrap();
    let mut interp = Interp::new(Box::new(Fake::default()));
    if let Err(Stop::Error(e)) = interp.run(&program) {
        panic!("{e}");
    }
    interp
}

#[test]
fn rings_are_freed() {
    // every call leaves an env and a function that refer to each other, and an array
    // that contains itself
    let source = "
        fn leaky() {
            let ring = [1, 2];
            push(ring, ring);
            fn inner(n) { if n > 0 { return inner(n - 1); } return ring; }
            return inner(3);
        }
        let i = 0;
        while i < 1000 { leaky(); i = i + 1; }
        let kept = leaky();
        fn still_here() { return kept; }
    ";
    let mut interp = run(source);
    assert!(interp.memory.candidates() > 3000);
    interp.memory.collect();
    // leaky, still_here, kept, and what is at the top
    assert_eq!(interp.memory.candidates(), 4);
    let Some(Value::Array(kept)) = interp.globals.slots.borrow()[2].clone() else { panic!("kept is gone") };
    assert_eq!(kept.items.borrow().len(), 3);
}

#[test]
fn memory_stays_small() {
    // would need 8 GB if rings were never freed
    let source = "
        fn work() {
            let big = [];
            let text = \"0123456789012345678901234567890123456789\";
            while len(text) < 80000 { text = text + text; }
            fn inner() { return inner; }
            return len(text);
        }
        let i = 0;
        while i < 100000 { work(); i = i + 1; }
    ";
    let interp = run(source);
    assert!(interp.memory.candidates() < 100_000, "{}", interp.memory.candidates());
}

#[test]
fn deep_values_can_be_dropped() {
    // on the small stack of a test
    drop(run("
        let list = nil;
        let i = 0;
        while i < 300000 { list = [i, list]; i = i + 1; }
        fn cell(head, tail) { return fn() { return [head, tail]; }; }
        let chain = nil;
        i = 0;
        while i < 300000 { chain = cell(i, chain); i = i + 1; }
    "));
}

#[test]
fn deep_calls_fit_on_the_stack() {
    // four times less than what programs really have
    let test = || {
        let source = "
            fn down(n) {
                if n > 0 {
                    while true { if true { return [1 + down(n - 1)][0]; } else { nil; } }
                }
                return 0;
            }
            print(down(9999));
            fn forever(n) { return forever(n + 1); }
            forever(0);
        ";
        let want = "9999\nERROR: stack overflow (recursion too deep?) (line 9)\n";
        assert_eq!(output(source, &[]), want);
    };
    let size = if cfg!(debug_assertions) { 256 << 20 } else { 64 << 20 };
    std::thread::Builder::new().stack_size(size).spawn(test).unwrap().join().unwrap();
}

#[test]
fn a_session_keeps_its_variables() {
    let world = Fake::default();
    let mut interp = Interp::new(Box::new(world.clone()));
    let mut globals = Globals::default();
    for line in [
        "fn later() { return x + 1; }",
        "let oops = ",
        "later()",
        "let x = 41;",
        "print(later());",
        "fn len(a) { return 7; }",
        "print(len([]), rand() < 1, clock());",
    ] {
        if let Ok(program) = parse(line.as_bytes(), &mut globals) {
            let _ = interp.run(&program);
        }
    }
    assert_eq!(String::from_utf8_lossy(&world.printed.borrow()), "42\n7 true 1700000000.123\n");
}
