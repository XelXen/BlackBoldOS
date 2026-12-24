//! A dive into the Mandelbrot set, as deep as you like, and every point is right.

#![cfg_attr(not(test), no_std)]

extern crate alloc;

mod circles;
mod colors;
pub mod diver;
mod exact;
pub mod follow;
mod loops;
mod number;
mod path;
pub mod picture;
#[cfg(test)]
mod tests;
pub mod view;
mod walk;
