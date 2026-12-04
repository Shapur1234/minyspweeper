//! Typed error enums for pattern construction, parsing, and compilation

use thiserror::Error;

/// Top-level error returned by pattern operations
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum PatternError {
    /// Pattern dimensions fall outside `1..=7 × 1..=7`
    #[error("Invalid pattern dimensions {width}x{height} (expected 1..=7)")]
    InvalidDimensions {
        /// Width in columns
        width: usize,
        /// Height in rows
        height: usize,
    },
    /// Anchor coordinate lies outside the pattern bounds
    #[error("Anchor ({}, {}) is outside {width}x{height} pattern", anchor.0, anchor.1)]
    AnchorOutOfBounds {
        /// Anchor `(x, y)` coordinate
        anchor: (u8, u8),
        /// Pattern width
        width: u8,
        /// Pattern height
        height: u8,
    },
    /// Pattern set exceeded its fixed capacity
    #[error("Pattern set capacity exceeded ({count} > {max})")]
    TooManyPatterns {
        /// Attempted pattern count
        count: usize,
        /// Maximum supported patterns
        max: usize,
    },
    /// Compiled pattern exceeded its maximum active term count
    #[error("Compiled pattern term count exceeded ({count} > {max})")]
    TooManyTerms {
        /// Active non-wildcard term count
        count: usize,
        /// Maximum supported terms
        max: usize,
    },
    /// Failed to parse an ASCII pattern
    #[error("Failed to parse pattern - {0}")]
    Parse(#[from] ParsePatternError),
}

/// Errors when parsing a pattern from ASCII text
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum ParsePatternError {
    /// Input contained no rows
    #[error("Pattern input is empty")]
    EmptyInput,
    /// Row length did not match the first row
    #[error("Row {row} has width {actual}, expected {expected}")]
    InconsistentRowWidth {
        /// Zero-based row index
        row: usize,
        /// Expected row width
        expected: usize,
        /// Actual row width
        actual: usize,
    },
    /// Unrecognized character in pattern text
    #[error("Invalid pattern character '{ch}' at ({col}, {row})")]
    InvalidChar {
        /// Zero-based row index
        row: usize,
        /// Zero-based column index
        col: usize,
        /// Unexpected character
        ch: char,
    },
}
