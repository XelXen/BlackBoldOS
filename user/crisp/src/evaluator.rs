//! Walks through the syntax tree and does what it says

use crate::ast::{Expr, Op, Program, Stmt};
use crate::collect::Collector;
use crate::math;
use crate::object::{show_number, Array, Env, Function, Str, Value};
use alloc::boxed::Box;
use alloc::format;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::cell::{Cell, RefCell};
use core::fmt::{Display, Formatter};

/// everything that a program can do outside of itself
pub trait World {
    fn print(&mut self, text: &[u8]);
    /// the next line, None at the end
    fn input(&mut self) -> Option<Vec<u8>>;
    fn read(&mut self, path: &str) -> Option<Vec<u8>>;
    fn write(&mut self, path: &str, data: &[u8]) -> bool;
    /// what stands behind the name of the program
    fn args(&mut self) -> Vec<Vec<u8>>;
    /// milliseconds since 1970
    fn clock(&mut self) -> i64;
    fn sleep(&mut self, ms: u64);
    /// at least the lower 53 bits have to be random
    fn random(&mut self) -> u64;
    /// was ctrl-c pressed?
    fn interrupted(&mut self) -> bool;
}

pub struct Error {
    pub message: String,
    /// 0 until we know it
    pub line: u32,
}

impl Display for Error {
    fn fmt(&self, f: &mut Formatter) -> core::fmt::Result {
        write!(f, "ERROR: {}", self.message)?;
        match self.line {
            0 => Ok(()),
            line => write!(f, " (line {line})"),
        }
    }
}

/// why the program doesn't just go on with the next thing
pub enum Stop {
    Error(Box<Error>),
    /// on the way out to the call
    Return(Value),
    /// on the way out to the loop, from this line
    Break(u32),
    Continue(u32),
    /// the program wants to end
    Exit(i32),
}

impl Stop {
    /// errors carry the line where they happened, the first one that knows it wins
    fn at(mut self, line: u32) -> Stop {
        if let Stop::Error(error) = &mut self {
            if error.line == 0 {
                error.line = line;
            }
        }
        self
    }
}

pub fn fail(message: impl Into<String>) -> Stop {
    Stop::Error(Box::new(Error { message: message.into(), line: 0 }))
}

pub type Result<T = Value> = core::result::Result<T, Stop>;

const MAX_CALL_DEPTH: usize = 10000;

pub struct Interp {
    pub world: Box<dyn World>,
    /// the variables at the top
    pub globals: Rc<Env>,
    depth: usize,
    pub(crate) memory: Collector,
    /// strings with a single letter, they are needed all the time
    letters: Vec<Option<Rc<Str>>>,
}

impl Interp {
    pub fn new(world: Box<dyn World>) -> Interp {
        Interp {
            world,
            globals: Env::new(Vec::new(), None),
            depth: 0,
            memory: Collector::new(),
            letters: vec![None; 128],
        }
    }

    /// gives the value of the last statement
    pub fn run(&mut self, program: &Program) -> Result {
        let globals = self.globals.clone();
        let count = globals.slots.borrow().len().max(program.globals);
        globals.slots.borrow_mut().resize(count, None);
        self.depth = 0;
        ended(self.block(&program.body, &globals))
    }

    // ---- making values ----

    pub fn string(&mut self, bytes: Vec<u8>) -> Value {
        self.memory.used(64 + bytes.len());
        Value::Str(Str::new(bytes))
    }

    pub fn array(&mut self, items: Vec<Value>) -> Value {
        self.memory.used(64 + items.len() * 16);
        let array = Rc::new(Array { items: RefCell::new(items), mark: Cell::new(0) });
        if let Some(item) = array.items.borrow().iter().find(|i| i.holds_others()) {
            self.memory.add_item(&array, item);
        }
        Value::Array(array)
    }

    // ---- statements ----

    fn block(&mut self, body: &[Stmt], env: &Rc<Env>) -> Result {
        let mut last = Value::Nil;
        for stmt in body {
            last = self.stmt(stmt, env)?;
        }
        Ok(last)
    }

    fn stmt(&mut self, stmt: &Stmt, env: &Rc<Env>) -> Result {
        match stmt {
            Stmt::Expr(expr) => self.expr(expr, env),
            Stmt::Let { slot, value } => {
                let value = self.expr(value, env)?;
                env.set(*slot, value.clone());
                Ok(value)
            }
            Stmt::Assign { name, slot, value } => {
                let value = self.expr(value, env)?;
                match name.places().iter().find(|p| env.up(p.up).has(p.slot)) {
                    Some(place) => env.up(place.up).set(place.slot, value.clone()),
                    None => env.set(*slot, value.clone()),
                }
                Ok(value)
            }
            Stmt::IndexAssign { left, index, value, line } => {
                let left = self.expr(left, env)?;
                let index = self.expr(index, env)?;
                let value = self.expr(value, env)?;
                self.set_index(&left, &index, &value).map_err(|stop| stop.at(*line))?;
                Ok(value)
            }
            Stmt::While { cond, body } => self.while_(cond, body, env),
            Stmt::Return(value) => Err(Stop::Return(self.expr(value, env)?)),
            Stmt::Break(line) => Err(Stop::Break(*line)),
            Stmt::Continue(line) => Err(Stop::Continue(*line)),
        }
    }

    /// yields the value of the last round that went to the end
    fn while_(&mut self, cond: &Expr, body: &[Stmt], env: &Rc<Env>) -> Result {
        let mut last = Value::Nil;
        loop {
            if self.world.interrupted() {
                return Err(fail("interrupted"));
            }
            if !self.expr(cond, env)?.truthy() {
                return Ok(last);
            }
            match self.block(body, env) {
                Ok(value) => last = value,
                Err(Stop::Break(_)) => return Ok(last),
                Err(Stop::Continue(_)) => {}
                Err(stop) => return Err(stop),
            }
        }
    }

    // ---- expressions ----

    fn expr(&mut self, expr: &Expr, env: &Rc<Env>) -> Result {
        match expr {
            Expr::Number(n) => Ok(Value::Number(*n)),
            Expr::Name { name, line } => {
                for place in name.places() {
                    if let Some(value) = env.up(place.up).get(place.slot) {
                        return Ok(value);
                    }
                }
                match name.builtin {
                    Some(builtin) => Ok(Value::Builtin(builtin)),
                    None => {
                        let message = format!("undefined variable: {} (did you forget let?)", name.text);
                        Err(fail(message).at(*line))
                    }
                }
            }
            Expr::Infix { op, sides, line } => {
                let left = self.expr(&sides[0], env)?;
                let right = self.expr(&sides[1], env)?;
                self.infix(*op, &left, &right).map_err(|stop| stop.at(*line))
            }
            Expr::Call { function, args, line } => self.call(function, args, *line, env),
            Expr::Index { sides, line } => {
                let left = self.expr(&sides[0], env)?;
                let index = self.expr(&sides[1], env)?;
                self.index(&left, &index).map_err(|stop| stop.at(*line))
            }
            Expr::If(if_) => {
                let yes = self.expr(&if_.cond, env)?.truthy();
                self.block(if yes { &if_.yes } else { &if_.no }, env)
            }
            Expr::And(sides) => {
                let both = self.expr(&sides[0], env)?.truthy() && self.expr(&sides[1], env)?.truthy();
                Ok(Value::Bool(both))
            }
            Expr::Or(sides) => {
                let any = self.expr(&sides[0], env)?.truthy() || self.expr(&sides[1], env)?.truthy();
                Ok(Value::Bool(any))
            }
            Expr::Not(right) => Ok(Value::Bool(!self.expr(right, env)?.truthy())),
            Expr::Minus { right, line } => match self.expr(right, env)? {
                Value::Number(n) => Ok(Value::Number(math::negate(n))),
                _ => Err(fail("minus on non-number").at(*line)),
            },
            Expr::Nil => Ok(Value::Nil),
            Expr::Bool(b) => Ok(Value::Bool(*b)),
            Expr::Str(text) => Ok(Value::Str(text.clone())),
            Expr::Array(items) => {
                let items = self.all(items, env)?;
                Ok(self.array(items))
            }
            Expr::Block(body) => self.block(body, env),
            Expr::Fn(code) => {
                let function = Function { code: code.clone(), env: env.clone(), mark: Cell::new(0) };
                let function = Rc::new(function);
                self.memory.add_fn(&function);
                Ok(Value::Fn(function))
            }
        }
    }

    fn all(&mut self, exprs: &[Expr], env: &Rc<Env>) -> Result<Vec<Value>> {
        let mut values = Vec::with_capacity(exprs.len());
        for expr in exprs {
            values.push(self.expr(expr, env)?);
        }
        Ok(values)
    }

    fn call(&mut self, function: &Expr, args: &[Expr], line: u32, env: &Rc<Env>) -> Result {
        match self.expr(function, env)? {
            Value::Fn(function) => {
                let code = &function.code;
                // the arguments are the first variables of the new call
                let mut slots = Vec::with_capacity(code.slots.max(args.len()));
                for arg in args {
                    slots.push(Some(self.expr(arg, env)?));
                }
                if args.len() != code.params.len() {
                    let (want, got) = (code.params.len(), args.len());
                    return Err(fail(format!("wrong number of args: want {want} got {got}")).at(line));
                }
                if !code.in_order {
                    let values = core::mem::replace(&mut slots, vec![None; code.slots]);
                    for (slot, value) in code.params.iter().zip(values) {
                        slots[*slot as usize] = value;
                    }
                }
                slots.resize(code.slots, None);
                self.enter(&function, slots).map_err(|stop| stop.at(line))
            }
            Value::Builtin(builtin) => {
                let args = self.all(args, env)?;
                (builtin.run)(self, &args).map_err(|stop| stop.at(line))
            }
            other => {
                self.all(args, env)?;
                Err(fail(format!("not a function: got {}", other.kind())).at(line))
            }
        }
    }

    fn enter(&mut self, function: &Function, slots: Vec<Option<Value>>) -> Result {
        if self.depth >= MAX_CALL_DEPTH {
            return Err(fail("stack overflow (recursion too deep?)"));
        }
        if self.world.interrupted() {
            return Err(fail("interrupted"));
        }
        let env = Env::new(slots, Some(function.env.clone()));
        self.depth += 1;
        let result = self.block(&function.code.body, &env);
        self.depth -= 1;
        ended(result)
    }

    fn infix(&mut self, op: Op, left: &Value, right: &Value) -> Result {
        match (left, right) {
            (Value::Number(l), Value::Number(r)) => numbers(op, *l, *r),
            (Value::Str(l), Value::Str(r)) => {
                let (l, r) = (&l.bytes, &r.bytes);
                Ok(Value::Bool(match op {
                    Op::Add => {
                        let mut both = Vec::with_capacity(l.len() + r.len());
                        both.extend(l);
                        both.extend(r);
                        return Ok(self.string(both));
                    }
                    Op::Equal => l == r,
                    Op::NotEqual => l != r,
                    Op::Less => l < r,
                    Op::Greater => l > r,
                    Op::LessEqual => l <= r,
                    Op::GreaterEqual => l >= r,
                    _ => return Err(fail(format!("bad string op: {}", op.sign()))),
                }))
            }
            _ if op == Op::Equal => Ok(Value::Bool(left.equals(right))),
            _ if op == Op::NotEqual => Ok(Value::Bool(!left.equals(right))),
            _ if left.kind() != right.kind() => {
                Err(fail(format!("cannot apply {} to {} and {}", op.sign(), left.kind(), right.kind())))
            }
            _ => Err(fail(format!("unknown op: {}", op.sign()))),
        }
    }

    fn index(&mut self, left: &Value, index: &Value) -> Result {
        match left {
            Value::Array(array) => {
                let items = array.items.borrow();
                Ok(items[position(index, items.len())?].clone())
            }
            Value::Str(text) => {
                let at = position(index, text.len())?;
                Ok(self.letter(text.part(at, at + 1)))
            }
            other => Err(fail(format!("cannot index {}", other.kind()))),
        }
    }

    /// a string with a single character
    pub fn letter(&mut self, bytes: Vec<u8>) -> Value {
        match bytes[..] {
            [b @ 0..=127] => {
                let letter = self.letters[b as usize].get_or_insert_with(|| Str::new(bytes));
                Value::Str(letter.clone())
            }
            _ => self.string(bytes),
        }
    }

    fn set_index(&mut self, left: &Value, index: &Value, value: &Value) -> Result<()> {
        match left {
            Value::Array(array) => {
                let at = position(index, array.items.borrow().len())?;
                let old = core::mem::replace(&mut array.items.borrow_mut()[at], value.clone());
                drop(old);
                self.memory.add_item(array, value);
                Ok(())
            }
            Value::Str(_) => Err(fail("strings cannot be changed in place")),
            other => Err(fail(format!("cannot index {}", other.kind()))),
        }
    }
}

/// a function or the program is over. return was meant for it, break was not
fn ended(result: Result) -> Result {
    match result {
        Err(Stop::Return(value)) => Ok(value),
        Err(Stop::Break(line) | Stop::Continue(line)) => Err(fail("break/continue outside loop").at(line)),
        other => other,
    }
}

fn numbers(op: Op, l: f64, r: f64) -> Result {
    Ok(match op {
        Op::Add => Value::Number(math::add(l, r)),
        Op::Subtract => Value::Number(math::subtract(l, r)),
        Op::Multiply => Value::Number(math::multiply(l, r)),
        Op::Divide if math::is_zero(r) => return Err(fail("division by zero")),
        Op::Divide => Value::Number(math::divide(l, r)),
        Op::Modulo if math::is_zero(r) => return Err(fail("modulo by zero")),
        Op::Modulo => Value::Number(math::modulo(l, r)),
        Op::Less => Value::Bool(math::less(l, r)),
        Op::Greater => Value::Bool(math::less(r, l)),
        Op::LessEqual => Value::Bool(math::less_equal(l, r)),
        Op::GreaterEqual => Value::Bool(math::less_equal(r, l)),
        Op::Equal => Value::Bool(math::equal(l, r)),
        Op::NotEqual => Value::Bool(!math::equal(l, r)),
    })
}

/// an index value -> a place in something that is `len` long
fn position(index: &Value, len: usize) -> Result<usize> {
    let Value::Number(n) = index else {
        return Err(fail(format!("index must be a number, got {}", index.kind())));
    };
    math::index(*n, len).ok_or_else(|| {
        let shown = show_number(*n);
        fail(if math::equal(*n, math::trunc(*n)) {
            format!("index {shown} out of range (length {len})")
        } else {
            format!("index must be a whole number, got {shown}")
        })
    })
}
