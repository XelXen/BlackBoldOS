//! Functions that are always there

use crate::evaluator::{fail, Interp, Result, Stop};
use crate::lexer::decode;
use crate::math;
use crate::object::{show_number, Value};
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::str::from_utf8;

pub struct Builtin {
    pub name: &'static str,
    pub run: fn(&mut Interp, &[Value]) -> Result,
}

pub fn find(name: &str) -> Option<&'static Builtin> {
    BUILTINS.iter().find(|b| b.name == name)
}

/// checks how many arguments there are, says it like "len takes 1 arg"
fn takes<'a, const N: usize>(name: &str, args: &'a [Value]) -> Result<&'a [Value; N]> {
    let plural = if N == 1 { "" } else { "s" };
    args.try_into().map_err(|_| fail(format!("{name} takes {N} arg{plural}")))
}

/// for those that get a number and nothing else
fn number(name: &str, args: &[Value]) -> Result<f64> {
    match takes(name, args)? {
        [Value::Number(n)] => Ok(*n),
        _ => Err(fail(format!("{name} only works on numbers"))),
    }
}

/// min and max
fn pick(name: &str, args: &[Value], better: fn(f64, f64) -> bool) -> Result {
    let mut best = None;
    for arg in args {
        let Value::Number(n) = arg else { return Err(fail(format!("{name} only works on numbers"))) };
        if best.is_none_or(|best| better(*n, best)) {
            best = Some(*n);
        }
    }
    best.map(Value::Number).ok_or_else(|| fail(format!("{name} needs at least 1 arg")))
}

fn wrong(name: &str, works: &str, got: &Value) -> Stop {
    fail(format!("{name} {works}, got {}", got.kind()))
}

pub static BUILTINS: &[Builtin] = &[
    Builtin {
        name: "print",
        run: |crisp, args| {
            let mut line = Vec::new();
            for (i, arg) in args.iter().enumerate() {
                if i > 0 {
                    line.push(b' ');
                }
                line.extend(arg.show());
            }
            line.push(b'\n');
            crisp.world.print(&line);
            Ok(Value::Nil)
        },
    },
    Builtin {
        name: "input",
        run: |crisp, args| {
            if let Some(question) = args.first() {
                crisp.world.print(&question.show());
            }
            let Some(mut line) = crisp.world.input() else { return Ok(Value::Nil) };
            while let Some(b'\n' | b'\r') = line.last() {
                line.pop();
            }
            Ok(crisp.string(line))
        },
    },
    Builtin {
        name: "type",
        run: |crisp, args| {
            let [value] = takes("type", args)?;
            Ok(crisp.string(value.kind().into()))
        },
    },
    Builtin {
        name: "str",
        run: |crisp, args| match takes("str", args)? {
            [Value::Str(text)] => Ok(Value::Str(text.clone())),
            [value] => Ok(crisp.string(value.show())),
        },
    },
    Builtin {
        name: "num",
        run: |_, args| match takes("num", args)? {
            [Value::Number(n)] => Ok(Value::Number(*n)),
            [Value::Bool(b)] => Ok(Value::Number(if *b { 1.0 } else { 0.0 })),
            [Value::Str(text)] => match from_utf8(&text.bytes).ok().and_then(parse_number) {
                Some(n) => Ok(Value::Number(n)),
                None => {
                    Err(fail(format!("cannot convert to number: {}", String::from_utf8_lossy(&text.bytes))))
                }
            },
            _ => Err(fail("cannot convert to number")),
        },
    },
    Builtin { name: "abs", run: |_, args| Ok(Value::Number(math::abs(number("abs", args)?))) },
    Builtin { name: "floor", run: |_, args| Ok(Value::Number(math::floor(number("floor", args)?))) },
    Builtin { name: "sqrt", run: |_, args| Ok(Value::Number(math::sqrt(number("sqrt", args)?))) },
    Builtin { name: "min", run: |_, args| pick("min", args, math::less) },
    Builtin { name: "max", run: |_, args| pick("max", args, |a, b| math::less(b, a)) },
    Builtin {
        name: "rand",
        run: |crisp, args| {
            let [] = takes("rand", args)?;
            // 53 bits are as many as fit
            let bits = math::from_int((crisp.world.random() & ((1 << 53) - 1)) as i64);
            Ok(Value::Number(math::divide(bits, (1u64 << 53) as f64)))
        },
    },
    Builtin {
        name: "len",
        run: |_, args| {
            let len = match takes("len", args)? {
                [Value::Str(text)] => text.len(),
                [Value::Array(array)] => array.items.borrow().len(),
                [other] => return Err(wrong("len", "works on strings and arrays", other)),
            };
            Ok(Value::Number(math::from_int(len as i64)))
        },
    },
    // push(a, x) adds x at the end of a and gives a back
    Builtin {
        name: "push",
        run: |crisp, args| {
            let [list, item] = takes("push", args)?;
            let Value::Array(array) = list else { return Err(wrong("push", "works on arrays", list)) };
            array.items.borrow_mut().push(item.clone());
            crisp.memory.add_item(array, item);
            crisp.memory.used(16);
            Ok(list.clone())
        },
    },
    // pop(a) removes the last item of a and gives it back, nil when empty
    Builtin {
        name: "pop",
        run: |_, args| {
            let [list] = takes("pop", args)?;
            let Value::Array(array) = list else { return Err(wrong("pop", "works on arrays", list)) };
            let last = array.items.borrow_mut().pop();
            Ok(last.unwrap_or(Value::Nil))
        },
    },
    // slice(x, from) or slice(x, from, to): part of a string or array, without the
    // item at to. positions past either end are pulled back in
    Builtin {
        name: "slice",
        run: |crisp, args| {
            let (value, places) = match args {
                [value, places @ ..] if matches!(places.len(), 1 | 2) => (value, places),
                _ => return Err(fail("slice takes 2 or 3 args")),
            };
            match value {
                Value::Str(text) => {
                    let (from, to) = bounds(places, text.len())?;
                    Ok(crisp.string(text.part(from, to)))
                }
                Value::Array(array) => {
                    let len = array.items.borrow().len();
                    let (from, to) = bounds(places, len)?;
                    let part = array.items.borrow()[from..to].to_vec();
                    Ok(crisp.array(part))
                }
                other => Err(wrong("slice", "works on strings and arrays", other)),
            }
        },
    },
    // code("a") is 97, char(97) is "a"
    Builtin {
        name: "code",
        run: |_, args| match takes("code", args)? {
            [Value::Str(text)] if text.is_empty() => Err(fail("code needs a character, got an empty string")),
            [Value::Str(text)] => Ok(Value::Number(math::from_int(decode(&text.bytes).0 as i64))),
            [other] => Err(wrong("code", "works on strings", other)),
        },
    },
    Builtin {
        name: "char",
        run: |crisp, args| {
            let n = number("char", args)?;
            match math::index(n, char::MAX as usize + 1).and_then(|n| char::from_u32(n as u32)) {
                Some(c) => Ok(crisp.letter(String::from(c).into())),
                None => Err(fail(format!("char: {} is not a character code", show_number(n)))),
            }
        },
    },
    Builtin {
        name: "clock",
        run: |crisp, _| Ok(Value::Number(math::divide(math::from_int(crisp.world.clock()), 1000.0))),
    },
    Builtin {
        name: "sleep",
        run: |crisp, args| {
            let seconds = number("sleep", args)?;
            if math::less(0.0, seconds) {
                // what doesn't fit is negative, and as good as forever
                let ms = math::to_int(math::multiply(seconds, 1000.0));
                crisp.world.sleep(if ms < 0 { u64::MAX } else { ms as u64 });
            }
            Ok(Value::Nil)
        },
    },
    // args() is the list of words after the script name
    Builtin {
        name: "args",
        run: |crisp, args| {
            let [] = takes("args", args)?;
            let words = crisp.world.args();
            let words = words.into_iter().map(|word| crisp.string(word)).collect();
            Ok(crisp.array(words))
        },
    },
    // read(path) gives the whole file as a string, nil if it can't be read
    Builtin {
        name: "read",
        run: |crisp, args| match takes("read", args)? {
            [Value::Str(path)] => {
                let data = from_utf8(&path.bytes).ok().and_then(|path| crisp.world.read(path));
                Ok(data.map_or(Value::Nil, |data| crisp.string(data)))
            }
            [other] => Err(wrong("read", "needs a file name", other)),
        },
    },
    // write(path, x) replaces the file with str(x), and says if it worked
    Builtin {
        name: "write",
        run: |crisp, args| match takes("write", args)? {
            [Value::Str(path), value] => {
                let done = from_utf8(&path.bytes).is_ok_and(|path| crisp.world.write(path, &value.show()));
                Ok(Value::Bool(done))
            }
            [other, _] => Err(wrong("write", "needs a file name", other)),
        },
    },
    Builtin {
        name: "exit",
        run: |_, args| {
            let status = if args.is_empty() { 0.0 } else { number("exit", args)? };
            Err(Stop::Exit((math::to_int(status) & 255) as i32))
        },
    },
];

/// from and the optional to, pulled back into 0..=len
fn bounds(places: &[Value], len: usize) -> Result<(usize, usize)> {
    let mut found = [0, len];
    for (found, place) in found.iter_mut().zip(places) {
        let Value::Number(n) = place else {
            return Err(fail(format!("slice positions must be numbers, got {}", place.kind())));
        };
        if !math::equal(*n, math::trunc(*n)) {
            let shown = show_number(*n);
            return Err(fail(format!("slice positions must be whole numbers, got {shown}")));
        }
        *found = if math::less(*n, 0.0) { 0 } else { math::index(*n, len).unwrap_or(len) };
    }
    Ok((found[0].min(found[1]), found[1]))
}

/// plain decimal numbers with an optional exponent, plus what str() prints for
/// infinity and nan
fn parse_number(text: &str) -> Option<f64> {
    let text = text.trim();
    match text {
        "+Inf" => return Some(f64::INFINITY),
        "-Inf" => return Some(f64::NEG_INFINITY),
        "NaN" => return Some(f64::NAN),
        _ => {}
    }
    if !text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'+' | b'-' | b'.' | b'e' | b'E')) {
        return None;
    }
    // too large is an error here, unlike in a program
    text.parse().ok().filter(|n: &f64| n.is_finite())
}
