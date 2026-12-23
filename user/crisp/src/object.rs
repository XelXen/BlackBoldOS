//! Values, and the variables they are kept in

use crate::ast::Code;
use crate::builtins::Builtin;
use crate::lexer::decode;
use crate::math;
use alloc::format;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::{Cell, OnceCell, RefCell};

#[derive(Clone)]
pub enum Value {
    Nil,
    Bool(bool),
    Number(f64),
    Str(Rc<Str>),
    Array(Rc<Array>),
    Fn(Rc<Function>),
    Builtin(&'static Builtin),
}

impl Value {
    /// what type() says
    pub fn kind(&self) -> &'static str {
        match self {
            Value::Nil => "NIL",
            Value::Bool(_) => "BOOL",
            Value::Number(_) => "NUMBER",
            Value::Str(_) => "STRING",
            Value::Array(_) => "ARRAY",
            Value::Fn(_) => "FUNCTION",
            Value::Builtin(_) => "BUILTIN",
        }
    }

    pub fn truthy(&self) -> bool {
        match self {
            Value::Nil => false,
            Value::Bool(b) => *b,
            Value::Number(n) => !math::is_zero(*n),
            Value::Str(s) => !s.bytes.is_empty(),
            _ => true,
        }
    }

    /// arrays and functions are only equal to themselves
    pub fn equals(&self, other: &Value) -> bool {
        match (self, other) {
            (Value::Nil, Value::Nil) => true,
            (Value::Bool(a), Value::Bool(b)) => a == b,
            (Value::Number(a), Value::Number(b)) => math::equal(*a, *b),
            (Value::Str(a), Value::Str(b)) => a.bytes == b.bytes,
            (Value::Array(a), Value::Array(b)) => Rc::ptr_eq(a, b),
            (Value::Fn(a), Value::Fn(b)) => Rc::ptr_eq(a, b),
            (Value::Builtin(a), Value::Builtin(b)) => core::ptr::eq(*a, *b),
            _ => false,
        }
    }

    /// can it lead to other values, maybe back to itself?
    pub fn holds_others(&self) -> bool {
        matches!(self, Value::Array(_) | Value::Fn(_))
    }

    /// what print() shows
    pub fn show(&self) -> Vec<u8> {
        let mut out = Vec::new();
        self.show_to(&mut out, &mut Vec::new());
        out
    }

    /// `inside` are the arrays that we are in the middle of
    fn show_to(&self, out: &mut Vec<u8>, inside: &mut Vec<*const Array>) {
        match self {
            Value::Nil => out.extend(b"nil"),
            Value::Bool(b) => out.extend(if *b { &b"true"[..] } else { b"false" }),
            Value::Number(n) => out.extend(show_number(*n).as_bytes()),
            Value::Str(s) => out.extend(&s.bytes),
            Value::Fn(_) => out.extend(b"<fn>"),
            Value::Builtin(b) => out.extend(format!("<builtin {}>", b.name).as_bytes()),
            Value::Array(array) => {
                let this = Rc::as_ptr(array);
                if inside.len() >= MAX_SHOWN_DEPTH || inside.contains(&this) {
                    return out.extend(b"[...]");
                }
                inside.push(this);
                out.push(b'[');
                for (i, item) in array.items.borrow().iter().enumerate() {
                    if i > 0 {
                        out.extend(b", ");
                    }
                    match item {
                        Value::Str(s) => quote(&s.bytes, out),
                        other => other.show_to(out, inside),
                    }
                }
                out.push(b']');
                inside.pop();
            }
        }
    }
}

/// arrays nested deeper than this are shown as [...]
const MAX_SHOWN_DEPTH: usize = 100;

/// the way it would look in a program, for strings in arrays
fn quote(text: &[u8], out: &mut Vec<u8>) {
    out.push(b'"');
    for b in text {
        match b {
            b'\\' => out.extend(b"\\\\"),
            b'"' => out.extend(b"\\\""),
            b'\n' => out.extend(b"\\n"),
            b'\t' => out.extend(b"\\t"),
            b'\r' => out.extend(b"\\r"),
            0x1B => out.extend(b"\\e"),
            b => out.push(*b),
        }
    }
    out.push(b'"');
}

/// everyday numbers plainly (1000000, not 1e+06), with an exponent only if there
/// would be too many digits: below 1e-6 and from 1e21 on
pub fn show_number(n: f64) -> String {
    if math::is_zero(n) {
        return "0".into(); // no "-0"
    }
    let whole = math::to_int(n);
    if whole.unsigned_abs() < 1 << 53 && math::equal(math::from_int(whole), n) {
        return format!("{whole}"); // most of them, and this is faster
    }
    let size = math::abs(n);
    if !math::less(size, 1e-6) && math::less(size, 1e21) {
        let mut text = format!("{n}");
        round_to_even(&mut text, n, 0);
        return text;
    }
    if n.is_nan() {
        return "NaN".into();
    }
    if n.is_infinite() {
        return if n.is_sign_positive() { "+Inf".into() } else { "-Inf".into() };
    }
    // rust says 1e-7, go says 1e-07
    let text = format!("{n:e}");
    let (digits, exponent) = text.split_once('e').unwrap_or((&text, "0"));
    let (mut digits, exponent) = (String::from(digits), exponent.parse().unwrap_or(0));
    round_to_even(&mut digits, n, exponent);
    let sign = if exponent < 0 { '-' } else { '+' };
    format!("{digits}e{sign}{:02}", exponent.unsigned_abs())
}

/// `digits` are as few as possible to get back to `n`. if it is exactly in the middle
/// between two such numbers, rust takes the larger one and go the one that is even
fn round_to_even(digits: &mut String, n: f64, exponent: i32) {
    let bits = n.to_bits();
    // n is a whole number times 2^-behind, so it has this many digits behind the point
    let behind =
        1074 - (bits >> 52 & 0x7FF).saturating_sub(1) as i32 - (bits | 1 << 52).trailing_zeros() as i32;
    let shown = digits.find('.').map_or(0, |point| digits.len() - point - 1) as i32 - exponent;
    let last = digits.pop().unwrap_or('0') as u8;
    digits.push(last as char);
    if behind == shown + 1 && last % 2 == 1 {
        let mut other = digits.clone();
        other.pop();
        other.push((last - 1) as char);
        // next to a power of two the smaller one may be too far away
        if format!("{other}e{exponent}").parse() == Ok(n) {
            *digits = other;
        }
    }
}

/// text never changes once it is made. it can hold any bytes
pub struct Str {
    pub bytes: Vec<u8>,
    /// where every character starts. None: every byte is one
    starts: OnceCell<Option<Vec<u32>>>,
}

impl Str {
    pub fn new(bytes: Vec<u8>) -> Rc<Str> {
        Rc::new(Str { bytes, starts: OnceCell::new() })
    }

    /// remembers them, so that s[i] in a loop doesn't walk through all of it every time
    fn starts(&self) -> Option<&Vec<u32>> {
        let find = || {
            if self.bytes.is_ascii() {
                return None;
            }
            let (mut starts, mut at) = (Vec::new(), 0);
            while at < self.bytes.len() {
                starts.push(at as u32);
                at += decode(&self.bytes[at..]).1;
            }
            Some(starts)
        };
        self.starts.get_or_init(find).as_ref()
    }

    /// how many characters
    pub fn len(&self) -> usize {
        self.starts().map_or(self.bytes.len(), Vec::len)
    }

    pub fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }

    /// the characters from..to
    pub fn part(&self, from: usize, to: usize) -> Vec<u8> {
        let Some(starts) = self.starts() else { return self.bytes[from..to].into() };
        let byte = |i: usize| starts.get(i).map_or(self.bytes.len(), |start| *start as usize);
        let part = &self.bytes[byte(from)..byte(to)];
        if core::str::from_utf8(part).is_ok() {
            return part.into();
        }
        // broken bytes come out as \u{FFFD}, one for each
        let (mut fixed, mut at) = (String::new(), 0);
        while at < part.len() {
            let (c, len) = decode(&part[at..]);
            fixed.push(c);
            at += len;
        }
        fixed.into()
    }
}

/// `mark` is for collect.rs: 0 means that it doesn't know about this one
pub struct Array {
    pub items: RefCell<Vec<Value>>,
    pub mark: Cell<u32>,
}

pub struct Function {
    pub code: Rc<Code>,
    /// the variables around it
    pub env: Rc<Env>,
    pub mark: Cell<u32>,
}

/// the variables of one call
pub struct Env {
    pub slots: RefCell<Vec<Option<Value>>>,
    pub outer: Option<Rc<Env>>,
    pub mark: Cell<u32>,
}

impl Env {
    pub fn new(slots: Vec<Option<Value>>, outer: Option<Rc<Env>>) -> Rc<Env> {
        Rc::new(Env { slots: RefCell::new(slots), outer, mark: Cell::new(0) })
    }

    /// this many functions further out
    pub fn up(&self, count: u32) -> &Env {
        let mut env = self;
        for _ in 0..count {
            env = env.outer.as_ref().expect("the parser counted wrong");
        }
        env
    }

    pub fn get(&self, slot: u32) -> Option<Value> {
        self.slots.borrow()[slot as usize].clone()
    }

    pub fn has(&self, slot: u32) -> bool {
        self.slots.borrow()[slot as usize].is_some()
    }

    pub fn set(&self, slot: u32, value: Value) {
        // the old value goes only after the borrow has ended, others may go with it
        let old = self.slots.borrow_mut()[slot as usize].replace(value);
        drop(old);
    }
}

// Values can be nested deeper than the stack is, like a list with a million items
// where each one is an array with the next one. So they are taken apart in a loop.

impl Drop for Array {
    fn drop(&mut self) {
        let items = self.items.get_mut();
        if items.iter().any(Value::holds_others) {
            take_apart(core::mem::take(items));
        }
    }
}

impl Drop for Env {
    fn drop(&mut self) {
        let slots = self.slots.get_mut();
        if slots.iter().flatten().any(Value::holds_others) {
            take_apart(slots.drain(..).flatten().collect());
        }
    }
}

fn take_apart(mut todo: Vec<Value>) {
    while let Some(value) = todo.pop() {
        match value {
            Value::Array(array) => {
                if let Some(mut array) = Rc::into_inner(array) {
                    todo.append(array.items.get_mut());
                }
            }
            Value::Fn(function) => {
                let mut env = Rc::into_inner(function).map(|f| f.env);
                while let Some(mut last) = env.and_then(Rc::into_inner) {
                    todo.extend(last.slots.get_mut().drain(..).flatten());
                    env = last.outer.take();
                }
            }
            _ => {}
        }
    }
}
