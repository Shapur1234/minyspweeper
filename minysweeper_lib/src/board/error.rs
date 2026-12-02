//! Typed error enums for board construction and bounds checking

use thiserror::Error;

use crate::board::types::{Coord, Dimensions};

/// Errors for coordinates outside playable bounds
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum BoundsError {
    /// Coordinate `(x, y)` is outside `width × height`
    #[error("Coordinate {coord} is outside {dimensions} board")]
    OutOfBounds {
        /// Out-of-bounds coordinate
        coord: Coord,
        /// Playable board dimensions
        dimensions: Dimensions,
    },
}

/// Errors returned by explicit board construction
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum BoardError {
    /// Coordinate fell outside playable bounds
    #[error("Bounds error - {0}")]
    Bounds(#[from] BoundsError),
    /// The same mine coordinate was supplied more than once
    #[error("Duplicate mine at {coord}")]
    DuplicateMine {
        /// Duplicated coordinate
        coord: Coord,
    },
    /// Mine placement left no safe cells on the board
    #[error("Board {dimensions} cannot contain mines in every cell")]
    NoSafeTiles {
        /// Board dimensions
        dimensions: Dimensions,
    },
}
