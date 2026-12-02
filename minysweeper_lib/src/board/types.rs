//! Validated board geometry and coordinate types

use std::fmt;

use bon::Builder;
use nutype::nutype;

/// Playable board width in tiles (`5..=50`)
#[nutype(
    validate(greater_or_equal = 5, less_or_equal = 50),
    default = 9,
    const_fn,
    derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)
)]
pub struct BoardWidth(u8);

/// Playable board height in tiles (`5..=50`)
#[nutype(
    validate(greater_or_equal = 5, less_or_equal = 50),
    default = 9,
    const_fn,
    derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)
)]
pub struct BoardHeight(u8);

/// Zero-based horizontal board coordinate (`0..=49`)
#[nutype(
    validate(less_or_equal = 49),
    default = 0,
    const_fn,
    derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)
)]
pub struct CoordX(u8);

/// Zero-based vertical board coordinate (`0..=49`)
#[nutype(
    validate(less_or_equal = 49),
    default = 0,
    const_fn,
    derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)
)]
pub struct CoordY(u8);

/// Adjacent mine count for a single tile (`0..=8`)
#[nutype(
    validate(less_or_equal = 8),
    default = 0,
    const_fn,
    derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)
)]
pub struct MineCount(u8);

impl MineCount {
    pub(crate) const fn from_nibble(nibble: u8) -> Self {
        match Self::try_new(nibble) {
            Ok(count) => count,
            Err(_) => unreachable!(),
        }
    }
}

/// Playable board dimensions
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Builder)]
pub struct Dimensions {
    #[builder(default)]
    width: BoardWidth,
    #[builder(default)]
    height: BoardHeight,
}

impl Dimensions {
    /// Returns the playable board width
    #[must_use]
    pub const fn width(self) -> BoardWidth {
        self.width
    }

    /// Returns the playable board height
    #[must_use]
    pub const fn height(self) -> BoardHeight {
        self.height
    }

    /// Returns the total number of playable cells
    #[must_use]
    pub const fn cell_count(self) -> u16 {
        let width = u16::from_le_bytes([self.width.into_inner(), 0]);
        let height = u16::from_le_bytes([self.height.into_inner(), 0]);
        width * height
    }

    /// Returns the maximum mine count leaving at least one safe cell
    #[must_use]
    pub const fn max_mines(self) -> u16 {
        self.cell_count().saturating_sub(1)
    }

    /// Returns `true` if `coord` lies within these dimensions
    #[must_use]
    pub const fn contains(self, coord: Coord) -> bool {
        coord.x.into_inner() < self.width.into_inner() && coord.y.into_inner() < self.height.into_inner()
    }
}

impl fmt::Display for Dimensions {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}x{}", self.width.into_inner(), self.height.into_inner())
    }
}

/// Zero-based playable board coordinate
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Builder)]
pub struct Coord {
    #[builder(default)]
    x: CoordX,
    #[builder(default)]
    y: CoordY,
}

impl Coord {
    /// Returns the zero-based column index
    #[must_use]
    pub const fn x(self) -> CoordX {
        self.x
    }

    /// Returns the zero-based row index
    #[must_use]
    pub const fn y(self) -> CoordY {
        self.y
    }

    /// Returns the row-major flat index within a board of `width`
    #[must_use]
    pub const fn flat_index(self, width: BoardWidth) -> usize {
        (self.y.into_inner() as usize) * (width.into_inner() as usize) + (self.x.into_inner() as usize)
    }
}

impl fmt::Display for Coord {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "({}, {})", self.x.into_inner(), self.y.into_inner())
    }
}
