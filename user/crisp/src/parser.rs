//! Tokens -> syntax tree

use crate::ast::*;
use crate::builtins;
use crate::lexer::{Kind, Lexer, Token};
use crate::object::Str;
use alloc::boxed::Box;
use alloc::format;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::cell::OnceCell;

const LOWEST: u8 = 1;
const PREFIX: u8 = 8;
const CALL: u8 = 9;

fn precedence(kind: Kind) -> u8 {
    match kind {
        Kind::LeftParen | Kind::LeftBracket => CALL,
        Kind::Or => 2,
        Kind::And => 3,
        Kind::Equal | Kind::NotEqual => 4,
        Kind::Less | Kind::Greater | Kind::LessEqual | Kind::GreaterEqual => 5,
        Kind::Plus | Kind::Minus => 6,
        Kind::Slash | Kind::Star | Kind::Percent => 7,
        _ => LOWEST,
    }
}

fn op(kind: Kind) -> Op {
    match kind {
        Kind::Plus => Op::Add,
        Kind::Minus => Op::Subtract,
        Kind::Star => Op::Multiply,
        Kind::Slash => Op::Divide,
        Kind::Percent => Op::Modulo,
        Kind::Less => Op::Less,
        Kind::Greater => Op::Greater,
        Kind::LessEqual => Op::LessEqual,
        Kind::GreaterEqual => Op::GreaterEqual,
        Kind::Equal => Op::Equal,
        Kind::NotEqual => Op::NotEqual,
        _ => unreachable!("{kind:?} is not an operator"),
    }
}

/// the variables of one function
#[derive(Default)]
struct Scope {
    outer: usize,
    names: Vec<Rc<str>>,
    /// all variables that its code talks about, wherever they live
    used: Vec<Rc<Name>>,
}

struct Parser<'a> {
    lexer: Lexer<'a>,
    cur: Token,
    peek: Token,
    /// only the first one, everything after it would be an echo
    error: Option<String>,
    /// all functions of the program, the first one is the program itself
    scopes: Vec<Scope>,
    /// the one that we are in
    scope: usize,
}

/// gives the first mistake, with its line
pub fn parse(source: &[u8], globals: &mut Globals) -> Result<Program, ParseError> {
    let mut lexer = Lexer::new(source);
    let top = Scope { names: core::mem::take(&mut globals.names), ..Scope::default() };
    let (cur, peek) = (lexer.next_token(), lexer.next_token());
    let mut p = Parser { lexer, cur, peek, error: None, scopes: vec![top], scope: 0 };
    let mut body = Vec::new();
    while p.cur.kind != Kind::Eof {
        if p.cur.kind != Kind::Semicolon {
            body.push(p.stmt());
        }
        p.next();
    }
    p.find_places();
    globals.names = core::mem::take(&mut p.scopes[0].names);
    match p.error {
        Some(error) => Err(error),
        None => Ok(Program { body, globals: globals.names.len() }),
    }
}

// Every function below starts on the first token of its construct and leaves
// cur on the last one.
impl Parser<'_> {
    /// one token forward. after an error everything reads as the end, so that the
    /// parser unwinds on its own
    fn next(&mut self) {
        if self.error.is_some() {
            self.cur = Token { kind: Kind::Eof, text: Vec::new(), line: self.cur.line };
            self.peek = self.cur.clone();
            return;
        }
        let next = self.lexer.next_token();
        self.cur = core::mem::replace(&mut self.peek, next);
    }

    fn fail(&mut self, line: u32, message: String) {
        if self.error.is_none() {
            self.error = Some(format!("line {line}: {message}"));
            self.next();
        }
    }

    /// steps onto the next token if it is the right one
    fn expect(&mut self, kind: Kind, place: &str) -> bool {
        if self.peek.kind != kind {
            let wanted = describe(kind, b"");
            let got = describe(self.peek.kind, &self.peek.text);
            self.fail(self.peek.line, format!("expected {wanted} {place}, got {got}"));
            return false;
        }
        self.next();
        true
    }

    /// the optional ; that ends a statement
    fn skip_semicolon(&mut self) {
        if self.peek.kind == Kind::Semicolon {
            self.next();
        }
    }

    fn text(&self) -> String {
        String::from_utf8_lossy(&self.cur.text).into_owned()
    }

    // ---- variables ----

    /// this function may have a variable that is called so
    fn define(&mut self, name: &str) -> u32 {
        slot(&mut self.scopes[self.scope].names, name)
    }

    fn mention(&mut self, text: &str) -> Rc<Name> {
        let used = &mut self.scopes[self.scope].used;
        if let Some(name) = used.iter().find(|n| *n.text == *text) {
            return name.clone();
        }
        let name =
            Rc::new(Name { text: text.into(), places: OnceCell::new(), builtin: builtins::find(text) });
        used.push(name.clone());
        name
    }

    /// now that all functions are known, find the ones that a variable can be in
    fn find_places(&mut self) {
        for first in 0..self.scopes.len() {
            for name in core::mem::take(&mut self.scopes[first].used) {
                let mut places = Vec::new();
                let (mut scope, mut up) = (first, 0);
                while scope != 0 {
                    if let Some(slot) = self.scopes[scope].names.iter().position(|n| *n == name.text) {
                        places.push(Place { up, slot: slot as u32 });
                    }
                    scope = self.scopes[scope].outer;
                    up += 1;
                }
                // always at the top too, a later line of the repl may define it there
                places.push(Place { up, slot: slot(&mut self.scopes[0].names, &name.text) });
                let _ = name.places.set(places);
            }
        }
    }

    // ---- statements ----

    fn stmt(&mut self) -> Stmt {
        let line = self.cur.line;
        match self.cur.kind {
            Kind::Break => {
                self.skip_semicolon();
                return Stmt::Break(line);
            }
            Kind::Continue => {
                self.skip_semicolon();
                return Stmt::Continue(line);
            }
            Kind::Return => return self.return_(),
            Kind::While => return self.while_(),
            Kind::If => return Stmt::Expr(self.if_()),
            Kind::Let => return self.let_(),
            Kind::Fn if self.peek.kind == Kind::Name => {
                self.next();
                let slot = self.define(&self.text());
                return Stmt::Let { slot, value: self.function() };
            }
            Kind::Name if self.peek.kind == Kind::Assign => {
                let text = self.text();
                let (name, slot) = (self.mention(&text), self.define(&text));
                self.next();
                self.next();
                let value = self.expr(LOWEST);
                self.skip_semicolon();
                return Stmt::Assign { name, slot, value };
            }
            _ => {}
        }
        let expr = self.expr(LOWEST);
        if self.peek.kind == Kind::Assign {
            let Expr::Index { sides, line } = expr else {
                self.fail(self.peek.line, "can only assign to a name or an element like a[i]".into());
                return Stmt::Expr(Expr::Nil);
            };
            self.next();
            self.next();
            let value = self.expr(LOWEST);
            self.skip_semicolon();
            let [left, index] = *sides;
            return Stmt::IndexAssign { left, index, value, line };
        }
        self.skip_semicolon();
        Stmt::Expr(expr)
    }

    /// nothing follows, so the value is nil
    fn at_end(&self) -> bool {
        matches!(self.peek.kind, Kind::Semicolon | Kind::RightBrace | Kind::Eof)
    }

    fn return_(&mut self) -> Stmt {
        if self.at_end() {
            self.skip_semicolon();
            return Stmt::Return(Expr::Nil);
        }
        self.next();
        let value = self.expr(LOWEST);
        self.skip_semicolon();
        Stmt::Return(value)
    }

    fn let_(&mut self) -> Stmt {
        if !self.expect(Kind::Name, "after let") {
            return Stmt::Expr(Expr::Nil);
        }
        let name = self.text();
        let slot = self.define(&name);
        let mut value = Expr::Nil;
        if !self.at_end() && self.expect(Kind::Assign, &format!("after let {name}")) {
            self.next();
            value = self.expr(LOWEST);
        }
        self.skip_semicolon();
        Stmt::Let { slot, value }
    }

    fn while_(&mut self) -> Stmt {
        self.next();
        let cond = self.expr(LOWEST);
        let found = self.expect(Kind::LeftBrace, "after while condition");
        Stmt::While { cond, body: if found { self.block() } else { Vec::new() } }
    }

    fn block(&mut self) -> Block {
        let mut body = Vec::new();
        let start = self.cur.line;
        self.next();
        while self.cur.kind != Kind::RightBrace {
            if self.cur.kind == Kind::Eof {
                self.fail(self.cur.line, format!("expected }} to close {{ from line {start}"));
                return body;
            }
            if self.cur.kind != Kind::Semicolon {
                body.push(self.stmt());
            }
            self.next();
        }
        body
    }

    // ---- expressions ----

    fn expr(&mut self, least: u8) -> Expr {
        let line = self.cur.line;
        let mut left = match self.cur.kind {
            // too large ones become +Inf, which is what we want
            Kind::Number => Expr::Number(self.text().parse().unwrap_or(0.0)),
            Kind::Str => Expr::Str(Str::new(core::mem::take(&mut self.cur.text))),
            Kind::True => Expr::Bool(true),
            Kind::False => Expr::Bool(false),
            Kind::Nil => Expr::Nil,
            Kind::Name => Expr::Name { name: self.mention(&self.text()), line },
            Kind::Bang => {
                self.next();
                Expr::Not(Box::new(self.expr(PREFIX)))
            }
            Kind::Minus => {
                self.next();
                Expr::Minus { right: Box::new(self.expr(PREFIX)), line }
            }
            Kind::LeftParen => {
                self.next();
                let inside = self.expr(LOWEST);
                if !self.expect(Kind::RightParen, &format!("to close ( from line {line}")) {
                    return inside;
                }
                inside
            }
            Kind::LeftBracket => Expr::Array(self.list(Kind::RightBracket, "after array items")),
            // fn, if and { } end at their closing brace. nothing may follow it, so a
            // new statement can start right after without a semicolon
            Kind::Fn => return self.function(),
            Kind::If => return self.if_(),
            Kind::LeftBrace => return Expr::Block(self.block()),
            _ => {
                let got = describe(self.cur.kind, &self.cur.text);
                self.fail(line, format!("expected an expression, got {got}"));
                return Expr::Nil;
            }
        };
        while least < precedence(self.peek.kind) {
            self.next();
            let (kind, line) = (self.cur.kind, self.cur.line);
            if kind == Kind::LeftParen {
                let args = self.list(Kind::RightParen, "after arguments");
                left = Expr::Call { function: Box::new(left), args, line };
                continue;
            }
            self.next();
            if kind == Kind::LeftBracket {
                let index = self.expr(LOWEST);
                left = Expr::Index { sides: Box::new([left, index]), line };
                if !self.expect(Kind::RightBracket, "after index") {
                    return left;
                }
                continue;
            }
            let sides = Box::new([left, self.expr(precedence(kind))]);
            left = match kind {
                Kind::And => Expr::And(sides),
                Kind::Or => Expr::Or(sides),
                _ => Expr::Infix { op: op(kind), sides, line },
            };
        }
        left
    }

    fn if_(&mut self) -> Expr {
        self.next();
        let cond = self.expr(LOWEST);
        let (mut yes, mut no) = (Vec::new(), Vec::new());
        if self.expect(Kind::LeftBrace, "after if condition") {
            yes = self.block();
            if self.peek.kind == Kind::Else {
                self.next();
                if self.peek.kind == Kind::If {
                    self.next();
                    no = vec![Stmt::Expr(self.if_())];
                } else if self.expect(Kind::LeftBrace, "after else") {
                    no = self.block();
                }
            }
        }
        Expr::If(Box::new(If { cond, yes, no }))
    }

    /// comma separated expressions up to the closing token, starts on the opening
    /// one. a comma at the end is fine
    fn list(&mut self, closing: Kind, place: &str) -> Vec<Expr> {
        let mut list = Vec::new();
        while self.peek.kind != closing {
            self.next();
            list.push(self.expr(LOWEST));
            if self.peek.kind != Kind::Comma {
                break;
            }
            self.next();
        }
        self.expect(closing, place);
        list
    }

    /// starts on the token before the ( of the parameters
    fn function(&mut self) -> Expr {
        let outer = core::mem::replace(&mut self.scope, self.scopes.len());
        self.scopes.push(Scope { outer, ..Scope::default() });
        let mut params = Vec::new();
        let body = if self.params(&mut params) && self.expect(Kind::LeftBrace, "to start the fn body") {
            self.block()
        } else {
            Vec::new()
        };
        let in_order = params.iter().enumerate().all(|(i, slot)| i as u32 == *slot);
        let slots = self.scopes[self.scope].names.len();
        self.scope = outer;
        Expr::Fn(Rc::new(Code { params, in_order, slots, body }))
    }

    fn params(&mut self, params: &mut Vec<u32>) -> bool {
        if !self.expect(Kind::LeftParen, "after fn") {
            return false;
        }
        if self.peek.kind == Kind::RightParen {
            self.next();
            return true;
        }
        loop {
            if !self.expect(Kind::Name, "as parameter name") {
                return false;
            }
            params.push(self.define(&self.text()));
            if self.peek.kind != Kind::Comma {
                return self.expect(Kind::RightParen, "after parameters");
            }
            self.next();
        }
    }
}

/// a token the way a person would call it
fn describe(kind: Kind, text: &[u8]) -> String {
    let text = String::from_utf8_lossy(text);
    match kind {
        Kind::Eof => "end of file".into(),
        Kind::Name if text.is_empty() => "a name".into(),
        Kind::Name => format!("name {text}"),
        Kind::Number => format!("number {text}"),
        Kind::Str => "a string".into(),
        _ if !text.is_empty() => text.into_owned(),
        Kind::Assign => "=".into(),
        Kind::LeftParen => "(".into(),
        Kind::RightParen => ")".into(),
        Kind::LeftBrace => "{".into(),
        Kind::RightBracket => "]".into(),
        other => unreachable!("the parser never expects {other:?}"),
    }
}
