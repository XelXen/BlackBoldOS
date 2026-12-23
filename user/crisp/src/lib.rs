//! The crisp language, without anything that needs an operating system. It follows
//! the go version (https://github.com/XelXen/crisp) file by file, and both have to
//! pass the same tests, see tests/crisp.

#![cfg_attr(not(test), no_std)]

extern crate alloc;

pub mod ast;
pub mod builtins;
mod collect;
pub mod evaluator;
pub mod lexer;
mod math;
pub mod object;
pub mod parser;
#[cfg(test)]
mod tests;

pub use evaluator::{Error, Interp, Stop, World};
pub use object::Value;
pub use parser::parse;

/// of the language, the same as in the crisp repo
pub const VERSION: &str = "0.2.0";
