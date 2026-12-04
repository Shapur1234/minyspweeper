//! Typed error enums for board bounds checking

use thiserror::Error;

use crate::board::types::{Coord, Dimensions};

/// Errors for coordinates outside playable bounds
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum BoundsError {
    /// Coordinate `(x, y)` is outside `width × height`
    #[error(
        "Coordinate ({}, {}) is outside {}x{} board",
        coord.x().into_inner(),
        coord.y().into_inner(),
        dimensions.width().into_inner(),
        dimensions.height().into_inner()
    )]
    OutOfBounds {
        /// Out-of-bounds coordinate
        coord: Coord,
        /// Playable board dimensions
        dimensions: Dimensions,
    },
}
