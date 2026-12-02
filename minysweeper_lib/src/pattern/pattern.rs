//! Bounded `1..=7 × 1..=7` pattern definitions and dihedral symmetry expansion

use std::str::FromStr;

use nutype::nutype;

use crate::{
    board::MineCount,
    pattern::{
        error::{ParsePatternError, PatternError},
        predicate::CellPredicate,
    },
};

/// Bounded pattern dimension (`1..=7`)
#[nutype(
    validate(greater_or_equal = 1, less_or_equal = 7),
    const_fn,
    derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)
)]
pub struct PatternDim(u8);

/// Anchor coordinate within a `1..=7 × 1..=7` pattern
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PatternAnchor {
    /// Zero-based column index within the pattern (`0..width`)
    pub x: u8,
    /// Zero-based row index within the pattern (`0..height`)
    pub y: u8,
}

impl PatternAnchor {
    /// Creates a pattern anchor at `(x, y)`
    #[must_use]
    pub const fn new(x: u8, y: u8) -> Self {
        Self { x, y }
    }
}

/// Validated `1..=7 × 1..=7` pattern grid with anchor
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DynamicPattern {
    width: PatternDim,
    height: PatternDim,
    anchor: PatternAnchor,
    cells: [[CellPredicate; 7]; 7],
}

impl DynamicPattern {
    /// Creates a validated [`DynamicPattern`] from dimensions, anchor, and a `7 × 7` backing grid
    ///
    /// # Errors
    ///
    /// Returns [`PatternError::AnchorOutOfBounds`] if `anchor` lies outside `width × height`
    pub const fn new(
        width: PatternDim,
        height: PatternDim,
        anchor: PatternAnchor,
        mut cells: [[CellPredicate; 7]; 7],
    ) -> Result<Self, PatternError> {
        let width_u8 = width.into_inner();
        let height_u8 = height.into_inner();
        if anchor.x >= width_u8 || anchor.y >= height_u8 {
            return Err(PatternError::AnchorOutOfBounds {
                anchor: (anchor.x, anchor.y),
                width: width_u8,
                height: height_u8,
            });
        }
        let width_usize = width_u8 as usize;
        let height_usize = height_u8 as usize;
        let mut y = 0usize;
        while y < 7 {
            let mut x = if y < height_usize { width_usize } else { 0 };
            while x < 7 {
                cells[y][x] = CellPredicate::ANY;
                x += 1;
            }
            y += 1;
        }
        Ok(Self {
            width,
            height,
            anchor,
            cells,
        })
    }

    /// Returns a copy of this pattern using a validated `anchor`
    ///
    /// # Errors
    ///
    /// Returns [`PatternError::AnchorOutOfBounds`] if `anchor` lies outside `width × height`
    pub const fn with_anchor(self, anchor: PatternAnchor) -> Result<Self, PatternError> {
        Self::new(self.width, self.height, anchor, self.cells)
    }

    /// Returns the pattern width
    #[must_use]
    pub const fn width(&self) -> PatternDim {
        self.width
    }

    /// Returns the pattern height
    #[must_use]
    pub const fn height(&self) -> PatternDim {
        self.height
    }

    /// Returns the pattern anchor
    #[must_use]
    pub const fn anchor(&self) -> PatternAnchor {
        self.anchor
    }

    /// Returns the raw `7 × 7` backing cell array
    #[must_use]
    pub(crate) const fn raw_cells(&self) -> &[[CellPredicate; 7]; 7] {
        &self.cells
    }

    /// Returns the predicate at `(x, y)` within the pattern
    #[must_use]
    pub const fn cell(&self, x: u8, y: u8) -> CellPredicate {
        if x < self.width.into_inner() && y < self.height.into_inner() {
            self.cells[y as usize][x as usize]
        } else {
            CellPredicate::NONE
        }
    }

    /// Expands and deduplicates the dihedral (`D_4`) symmetries
    ///
    /// # Panics
    ///
    /// Panics only if internal `1..=7` invariants are violated
    #[must_use]
    pub fn symmetries(&self) -> ([Self; 8], usize) {
        let width = usize::from(self.width.into_inner());
        let height = usize::from(self.height.into_inner());
        let anchor_x = usize::from(self.anchor.x);
        let anchor_y = usize::from(self.anchor.y);

        let mut out = [*self; 8];
        let mut count = 0usize;

        for transform in 0u8..8 {
            let mut grid = [[CellPredicate::ANY; 7]; 7];
            let (transformed_width, transformed_height) = if transform < 4 {
                (width, height)
            } else {
                (height, width)
            };
            let (new_anchor_x, new_anchor_y) = transform_coord(anchor_x, anchor_y, width, height, transform);

            for (y, row) in self.cells[..height].iter().enumerate() {
                for (x, &pred) in row[..width].iter().enumerate() {
                    let (new_x, new_y) = transform_coord(x, y, width, height, transform);
                    grid[new_y][new_x] = pred;
                }
            }

            let candidate = Self {
                width: PatternDim::try_new(u8::try_from(transformed_width).expect("transformed_width <= 7"))
                    .expect("1..=7"),
                height: PatternDim::try_new(u8::try_from(transformed_height).expect("transformed_height <= 7"))
                    .expect("1..=7"),
                anchor: PatternAnchor::new(
                    u8::try_from(new_anchor_x).expect("new_anchor_x < 7"),
                    u8::try_from(new_anchor_y).expect("new_anchor_y < 7"),
                ),
                cells: grid,
            };

            if !out[..count].contains(&candidate) {
                out[count] = candidate;
                count += 1;
            }
        }

        (out, count)
    }
}

impl FromStr for DynamicPattern {
    type Err = PatternError;

    fn from_str(input: &str) -> Result<Self, Self::Err> {
        let mut height = 0usize;
        let mut width: Option<usize> = None;
        let mut cells = [[CellPredicate::ANY; 7]; 7];

        for (y, line) in input.lines().enumerate() {
            height = y + 1;
            let mut col = 0usize;
            for ch in line.chars() {
                let pred = u8::try_from(ch)
                    .ok()
                    .and_then(parse_ascii_byte)
                    .ok_or(ParsePatternError::InvalidChar { row: y, col, ch })?;
                if y < 7 && col < 7 {
                    cells[y][col] = pred;
                }
                col += 1;
            }

            match width {
                None => width = Some(col),
                Some(expected) if col != expected => {
                    return Err(ParsePatternError::InconsistentRowWidth {
                        row: y,
                        expected,
                        actual: col,
                    }
                    .into());
                }
                Some(_) => {}
            }
        }

        if height == 0 {
            return Err(ParsePatternError::EmptyInput.into());
        }

        let resolved_width = width.unwrap_or(0);
        if !(1..=7).contains(&resolved_width) || !(1..=7).contains(&height) {
            return Err(PatternError::InvalidDimensions {
                width: resolved_width,
                height,
            });
        }

        let w_dim = PatternDim::try_new(u8::try_from(resolved_width).expect("1..=7")).expect("1..=7");
        let h_dim = PatternDim::try_new(u8::try_from(height).expect("1..=7")).expect("1..=7");
        Self::new(w_dim, h_dim, PatternAnchor::new(0, 0), cells)
    }
}

pub(crate) const fn transform_coord(x: usize, y: usize, w: usize, h: usize, transform: u8) -> (usize, usize) {
    match transform {
        0 => (x, y),
        1 => (w - 1 - x, y),
        2 => (x, h - 1 - y),
        3 => (w - 1 - x, h - 1 - y),
        4 => (y, x),
        5 => (h - 1 - y, x),
        6 => (y, w - 1 - x),
        7 => (h - 1 - y, w - 1 - x),
        _ => unreachable!(),
    }
}

const fn parse_ascii_byte(byte: u8) -> Option<CellPredicate> {
    match byte {
        b'0'..=b'8' => match MineCount::try_new(byte - b'0') {
            Ok(count) => Some(CellPredicate::revealed(count)),
            Err(_) => None,
        },
        b'#' => Some(CellPredicate::OUT_OF_BOUNDS),
        b'.' | b'_' => Some(CellPredicate::UNREVEALED),
        b'F' => Some(CellPredicate::FLAGGED),
        b'?' => Some(CellPredicate::QUESTION),
        b'*' | b' ' => Some(CellPredicate::ANY),
        b'H' => Some(CellPredicate::ANY_HIDDEN),
        b'C' => Some(CellPredicate::HIDDEN_CLICKABLE),
        b'R' => Some(CellPredicate::ANY_REVEALED),
        b'W' => Some(CellPredicate::WALL_OR_REVEALED),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_dynamic_pattern_parsing_errors_including_utf8() {
        assert_eq!(DynamicPattern::from_str(""), Err(ParsePatternError::EmptyInput.into()));
        assert_eq!(
            DynamicPattern::from_str("12\n1"),
            Err(ParsePatternError::InconsistentRowWidth {
                row: 1,
                expected: 2,
                actual: 1,
            }
            .into())
        );
        assert_eq!(
            DynamicPattern::from_str("12345678"),
            Err(PatternError::InvalidDimensions { width: 8, height: 1 })
        );
        assert_eq!(
            DynamicPattern::from_str("1.\né."),
            Err(ParsePatternError::InvalidChar {
                row: 1,
                col: 0,
                ch: 'é',
            }
            .into())
        );

        let pat = DynamicPattern::from_str("1.").unwrap();
        assert_eq!(
            pat.with_anchor(PatternAnchor::new(2, 0)),
            Err(PatternError::AnchorOutOfBounds {
                anchor: (2, 0),
                width: 2,
                height: 1,
            })
        );
    }
}
