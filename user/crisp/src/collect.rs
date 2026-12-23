//! Memory is freed as soon as the last reference to it is gone. That fails for
//! values that lead back to themselves: a function inside of a function is kept in
//! variables that it can see itself. So now and then, look for such rings.
//!
//! It works like in python: count the references among all candidates. Whoever has
//! more than that is in use somewhere else, and so is everything it leads to. The
//! rest only keeps itself alive.

use crate::object::{Array, Env, Function, Value};
use alloc::rc::{Rc, Weak};
use alloc::vec;
use alloc::vec::Vec;
use core::cell::Cell;

enum Candidate {
    Env(Weak<Env>),
    Fn(Weak<Function>),
    Array(Weak<Array>),
}

enum Node {
    Env(Rc<Env>),
    Fn(Rc<Function>),
    Array(Rc<Array>),
}

/// how much may pile up before we look, in bytes
const PATIENCE: usize = 8 << 20;

pub struct Collector {
    candidates: Vec<Candidate>,
    /// about how much memory was handed out since the last time
    handed_out: usize,
    limit: usize,
}

impl Collector {
    pub fn new() -> Collector {
        Collector { candidates: Vec::new(), handed_out: 0, limit: PATIENCE }
    }

    /// only variables that a function can see are interesting, others go away with
    /// the call that they belong to
    pub fn add_fn(&mut self, function: &Rc<Function>) {
        if function.env.mark.replace(1) == 0 {
            self.candidates.push(Candidate::Env(Rc::downgrade(&function.env)));
        }
        function.mark.set(1);
        self.candidates.push(Candidate::Fn(Rc::downgrade(function)));
        self.used(128);
    }

    /// an array got this item. most have only numbers and strings, never mind those
    pub fn add_item(&mut self, array: &Rc<Array>, item: &Value) {
        if item.holds_others() && array.mark.replace(1) == 0 {
            self.candidates.push(Candidate::Array(Rc::downgrade(array)));
            self.used(64);
        }
    }

    pub fn used(&mut self, bytes: usize) {
        self.handed_out += bytes;
        if self.handed_out > self.limit {
            self.collect();
        }
    }

    pub fn collect(&mut self) {
        let nodes: Vec<Node> = self.candidates.drain(..).filter_map(Candidate::upgrade).collect();
        for (i, node) in nodes.iter().enumerate() {
            node.mark().set(i as u32 + 1);
        }
        // one is ours
        let mut outside: Vec<usize> = nodes.iter().map(|n| n.references() - 1).collect();
        let mut steps = 0;
        for node in &nodes {
            node.each(&mut |i| {
                outside[i] -= 1;
                steps += 1;
            });
        }
        let mut alive = vec![false; nodes.len()];
        let mut todo = Vec::new();
        for i in 0..nodes.len() {
            if outside[i] > 0 && !alive[i] {
                alive[i] = true;
                todo.push(i);
            }
            while let Some(i) = todo.pop() {
                nodes[i].each(&mut |next| {
                    if !core::mem::replace(&mut alive[next], true) {
                        todo.push(next);
                    }
                });
            }
        }
        // cut the rings open, but let go of nothing before that is done
        let mut garbage = Vec::new();
        for (node, alive) in nodes.iter().zip(&alive) {
            if *alive {
                self.candidates.push(node.downgrade());
            } else {
                node.empty(&mut garbage);
            }
        }
        drop(nodes);
        drop(garbage);
        self.handed_out = 0;
        // if there is a lot to look at, do it less often
        self.limit = PATIENCE.max((self.candidates.len() * 128 + steps * 16) * 2);
    }

    #[cfg(test)]
    pub fn candidates(&self) -> usize {
        self.candidates.len()
    }
}

impl Candidate {
    fn upgrade(self) -> Option<Node> {
        match self {
            Candidate::Env(env) => env.upgrade().map(Node::Env),
            Candidate::Fn(function) => function.upgrade().map(Node::Fn),
            Candidate::Array(array) => array.upgrade().map(Node::Array),
        }
    }
}

impl Node {
    fn downgrade(&self) -> Candidate {
        match self {
            Node::Env(env) => Candidate::Env(Rc::downgrade(env)),
            Node::Fn(function) => Candidate::Fn(Rc::downgrade(function)),
            Node::Array(array) => Candidate::Array(Rc::downgrade(array)),
        }
    }

    fn mark(&self) -> &Cell<u32> {
        match self {
            Node::Env(env) => &env.mark,
            Node::Fn(function) => &function.mark,
            Node::Array(array) => &array.mark,
        }
    }

    fn references(&self) -> usize {
        match self {
            Node::Env(env) => Rc::strong_count(env),
            Node::Fn(function) => Rc::strong_count(function),
            Node::Array(array) => Rc::strong_count(array),
        }
    }

    /// calls `f` with the number of every node that this one refers to
    fn each(&self, f: &mut dyn FnMut(usize)) {
        let mut known = |mark: &Cell<u32>| {
            if mark.get() > 0 {
                f(mark.get() as usize - 1);
            }
        };
        let mut value = |value: &Value| match value {
            Value::Array(array) => known(&array.mark),
            Value::Fn(function) => known(&function.mark),
            _ => {}
        };
        match self {
            Node::Array(array) => array.items.borrow().iter().for_each(value),
            Node::Fn(function) => known(&function.env.mark),
            Node::Env(env) => {
                env.slots.borrow().iter().flatten().for_each(&mut value);
                if let Some(outer) = &env.outer {
                    known(&outer.mark);
                }
            }
        }
    }

    /// every ring goes through an array or a variable, because only those can change
    fn empty(&self, garbage: &mut Vec<Value>) {
        match self {
            Node::Env(env) => garbage.extend(env.slots.take().into_iter().flatten()),
            Node::Fn(_) => {}
            Node::Array(array) => garbage.append(&mut array.items.borrow_mut()),
        }
    }
}
