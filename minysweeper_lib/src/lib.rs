//! Core minesweeper board, SIMD pattern matcher, and constraint solver

#![feature(gen_blocks, portable_simd)]

pub mod board;
mod error;
#[cfg(feature = "pattern")]
pub mod pattern;
#[cfg(feature = "solver")]
pub mod solver;

pub use error::MinysweeperError;
