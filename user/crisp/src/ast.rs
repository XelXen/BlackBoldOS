//! What the parser makes out of a program

use crate::builtins::Builtin;
use crate::object::Str;
use alloc::boxed::Box;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::OnceCell;

pub type Block = Vec<Stmt>;

pub struct Program {
    pub body: Block,
    /// how many variables there are at the top now
    pub globals: usize,
}

/// a variable, as seen from one function. the parser already finds out where it can
/// live, so that nobody has to look up names while the program runs
pub struct Name {
    pub text: Rc<str>,
    pub(crate) places: OnceCell<Vec<Place>>,
    /// if there is no such variable
    pub builtin: Option<&'static Builtin>,
}

impl Name {
    /// from the inside to the outside. the first one that has a value counts
    pub fn places(&self) -> &[Place] {
        self.places.get().map_or(&[], |places| places)
    }
}

#[derive(Clone, Copy)]
pub struct Place {
    /// how many functions further out
    pub up: u32,
    /// which variable of that one
    pub slot: u32,
}

pub enum Stmt {
    Let {
        slot: u32,
        value: Expr,
    },
    /// `slot` is where it goes if there is no such variable yet
    Assign {
        name: Rc<Name>,
        slot: u32,
        value: Expr,
    },
    IndexAssign {
        left: Expr,
        index: Expr,
        value: Expr,
        line: u32,
    },
    While {
        cond: Expr,
        body: Block,
    },
    Return(Expr),
    Break(u32),
    Continue(u32),
    Expr(Expr),
}

pub enum Expr {
    Nil,
    Bool(bool),
    Number(f64),
    Str(Rc<Str>),
    Name { name: Rc<Name>, line: u32 },
    Array(Vec<Expr>),
    Not(Box<Expr>),
    Minus { right: Box<Expr>, line: u32 },
    And(Box<[Expr; 2]>),
    Or(Box<[Expr; 2]>),
    Infix { op: Op, sides: Box<[Expr; 2]>, line: u32 },
    Call { function: Box<Expr>, args: Vec<Expr>, line: u32 },
    Index { sides: Box<[Expr; 2]>, line: u32 },
    If(Box<If>),
    Block(Block),
    Fn(Rc<Code>),
}

pub struct If {
    pub cond: Expr,
    pub yes: Block,
    pub no: Block,
}

/// a function as it is written down. it needs an Env to be of any use
pub struct Code {
    /// the variables that get the arguments
    pub params: Vec<u32>,
    /// they are 0, 1, 2 and so on. always, unless two of them have the same name
    pub in_order: bool,
    /// all variables, with the parameters
    pub slots: usize,
    pub body: Block,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Op {
    Add,
    Subtract,
    Multiply,
    Divide,
    Modulo,
    Less,
    Greater,
    LessEqual,
    GreaterEqual,
    Equal,
    NotEqual,
}

impl Op {
    pub fn sign(self) -> &'static str {
        match self {
            Op::Add => "+",
            Op::Subtract => "-",
            Op::Multiply => "*",
            Op::Divide => "/",
            Op::Modulo => "%",
            Op::Less => "<",
            Op::Greater => ">",
            Op::LessEqual => "<=",
            Op::GreaterEqual => ">=",
            Op::Equal => "==",
            Op::NotEqual => "!=",
        }
    }
}

/// the names of variables at the top, from one line of the repl to the next
#[derive(Default)]
pub struct Globals {
    pub names: Vec<Rc<str>>,
}

impl Globals {
    pub fn slot(&mut self, name: &str) -> u32 {
        slot(&mut self.names, name)
    }
}

/// the place of a name in this list, it gets one if there is none
pub fn slot(names: &mut Vec<Rc<str>>, name: &str) -> u32 {
    let at = names.iter().position(|n| **n == *name).unwrap_or_else(|| {
        names.push(name.into());
        names.len() - 1
    });
    at as u32
}

pub type ParseError = String;
