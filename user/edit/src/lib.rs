//! The editor without its files and keys: those come from main.rs, or from a test.
//!
//! text.rs is the text of a file and its history, buffer.rs one open file with a
//! cursor, editor.rs everything around that, draw.rs how it looks.

#![cfg_attr(not(test), no_std)]

extern crate alloc;

mod buffer;
mod draw;
mod editor;
mod search;
mod syntax;
#[cfg(test)]
mod tests;
mod text;

pub use editor::{Editor, Files, Wish};
pub use text::Pos;
