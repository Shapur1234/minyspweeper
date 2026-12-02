//! Streaming SIMD scan iterators

use std::simd::{Mask, Simd};

use crate::{
    board::{Board, Coord, CoordX, CoordY, HALO},
    pattern::{
        compiled::{CompiledPattern, DynamicPatternSet, PatternMatch, PatternTerm},
        predicate::{PredicateOp, eval_op},
    },
};

struct RowRing<'a> {
    board: &'a Board,
    ring: [[u8; 80]; 16],
    valid_col_mask: u64,
    valid_col_simd_mask: Mask<i8, 64>,
    max_dy: i8,
    height: u8,
    next_y: u8,
}

impl<'a> RowRing<'a> {
    fn new(board: &'a Board, min_dy: i8, max_dy: i8) -> Self {
        let dims = board.dimensions();
        let width = dims.width().into_inner();
        let height = dims.height().into_inner();
        let mut ring = [[0u8; 80]; 16];
        let valid_col_mask = (1u64 << width) - 1;

        for offset in min_dy..max_dy {
            let gy = HALO
                .checked_add_signed(isize::from(offset))
                .expect("HALO + offset >= 1");
            ring[gy & 15][..64].copy_from_slice(&board.sanitized_row(gy).to_array());
        }

        Self {
            board,
            ring,
            valid_col_mask,
            valid_col_simd_mask: Mask::from_bitmask(valid_col_mask),
            max_dy,
            height,
            next_y: 0,
        }
    }

    fn empty(board: &'a Board) -> Self {
        let height = board.dimensions().height().into_inner();
        Self {
            board,
            ring: [[0u8; 80]; 16],
            valid_col_mask: 0,
            valid_col_simd_mask: Mask::splat(false),
            max_dy: 0,
            height,
            next_y: height,
        }
    }

    fn load_next_row(&mut self) -> Option<u8> {
        if self.next_y >= self.height {
            return None;
        }
        let y = self.next_y;
        self.next_y += 1;
        let gy = usize::from(y) + HALO;
        let load_gy = gy
            .checked_add_signed(isize::from(self.max_dy))
            .expect("gy + max_dy in 1..64");
        self.ring[load_gy & 15][..64].copy_from_slice(&self.board.sanitized_row(load_gy).to_array());
        Some(y)
    }

    fn eval_terms(&self, satisfiable: bool, terms: &[PatternTerm], y: u8) -> u64 {
        if !satisfiable {
            return 0;
        }
        let Some((&first, rest)) = terms.split_first() else {
            return self.valid_col_mask;
        };

        let gy = usize::from(y) + HALO;
        let mut acc = self.valid_col_simd_mask & self.eval_term(gy, first.dx, first.dy, first.op);
        if !acc.any() {
            return 0;
        }

        for term in rest {
            acc &= self.eval_term(gy, term.dx, term.dy, term.op);
            if !acc.any() {
                return 0;
            }
        }

        acc.to_bitmask()
    }

    #[inline]
    fn eval_term(&self, gy: usize, dx: i8, dy: i8, op: PredicateOp) -> Mask<i8, 64> {
        // `gy` is in 7..57 and `dy` is in -6..=+6, so `gy + dy` stays in 1..63
        let row_idx = gy.wrapping_add_signed(isize::from(dy)) & 15;
        // `dx` is in -6..=+6, so `7 + dx` stays in 1..=13
        let col_start = usize::from((7i8 + dx).cast_unsigned());
        let vector = Simd::<u8, 64>::from_slice(&self.ring[row_idx][col_start..col_start + 64]);
        eval_op(op, vector)
    }
}

fn pop_coord(bits: &mut u64, y: u8) -> Option<Coord> {
    if *bits == 0 {
        return None;
    }
    #[allow(clippy::cast_possible_truncation, reason = "valid_col_mask only sets bits 0..50")]
    let x = bits.trailing_zeros() as u8;
    *bits &= *bits - 1;
    let cx = CoordX::try_new(x).ok()?;
    let cy = CoordY::try_new(y).ok()?;
    Some(Coord::builder().x(cx).y(cy).build())
}

/// Streaming iterator yielding matching anchor [`Coord`]s for a [`CompiledPattern`]
#[derive(Debug)]
pub struct ScanMatches<'a> {
    pattern: &'a CompiledPattern,
    ring: RowRing<'a>,
    current_y: u8,
    current_bits: u64,
}

impl<'a> ScanMatches<'a> {
    pub(crate) fn new(pattern: &'a CompiledPattern, board: &'a Board) -> Self {
        let ring = if pattern.is_satisfiable() {
            let (min_dy, max_dy) = pattern.dy_bounds();
            RowRing::new(board, min_dy, max_dy)
        } else {
            RowRing::empty(board)
        };
        Self {
            pattern,
            ring,
            current_y: 0,
            current_bits: 0,
        }
    }
}

impl Iterator for ScanMatches<'_> {
    type Item = Coord;

    fn next(&mut self) -> Option<Self::Item> {
        if !self.pattern.is_satisfiable() {
            return None;
        }
        loop {
            if let Some(coord) = pop_coord(&mut self.current_bits, self.current_y) {
                return Some(coord);
            }
            let y = self.ring.load_next_row()?;
            self.current_y = y;
            self.current_bits = self
                .ring
                .eval_terms(self.pattern.is_satisfiable(), self.pattern.terms(), y);
        }
    }
}

/// Streaming iterator yielding [`PatternMatch`]es for a [`DynamicPatternSet`]
#[derive(Debug)]
pub struct DynamicSetScanMatches<'a> {
    set: &'a DynamicPatternSet,
    ring: RowRing<'a>,
    current_y: u8,
    pattern_idx: usize,
    current_bits: u64,
    row_loaded: bool,
}

impl<'a> DynamicSetScanMatches<'a> {
    pub(crate) fn new(set: &'a DynamicPatternSet, board: &'a Board) -> Self {
        let ring = if set.is_empty() {
            RowRing::empty(board)
        } else {
            let (min_dy, max_dy) = set.dy_bounds();
            RowRing::new(board, min_dy, max_dy)
        };
        Self {
            set,
            ring,
            current_y: 0,
            pattern_idx: 0,
            current_bits: 0,
            row_loaded: false,
        }
    }
}

impl Iterator for DynamicSetScanMatches<'_> {
    type Item = PatternMatch;

    fn next(&mut self) -> Option<Self::Item> {
        if self.set.is_empty() {
            return None;
        }
        loop {
            if let Some(coord) = pop_coord(&mut self.current_bits, self.current_y) {
                return Some(PatternMatch {
                    pattern_index: self.pattern_idx,
                    coord,
                });
            }

            if self.row_loaded && self.pattern_idx + 1 < self.set.len() {
                self.pattern_idx += 1;
            } else {
                let y = self.ring.load_next_row()?;
                self.current_y = y;
                self.pattern_idx = 0;
                self.row_loaded = true;
            }

            if let Some((satisfiable, terms)) = self.set.pattern_entry(self.pattern_idx) {
                self.current_bits = self.ring.eval_terms(satisfiable, terms, self.current_y);
            }
        }
    }
}

impl core::fmt::Debug for RowRing<'_> {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter
            .debug_struct("RowRing")
            .field("valid_col_mask", &self.valid_col_mask)
            .field("max_dy", &self.max_dy)
            .field("height", &self.height)
            .field("next_y", &self.next_y)
            .finish_non_exhaustive()
    }
}
