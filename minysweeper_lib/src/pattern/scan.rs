//! Streaming SIMD scan iterators

use std::simd::{Mask, Simd};

use crate::{
    board::{Board, Coord, CoordX, CoordY},
    pattern::{
        compiled::{CompiledPattern, CompiledPatternSet, DynamicPatternSet, PatternMatch},
        predicate::eval_op,
    },
};

const HALO: usize = 7;

struct RowRing<'a> {
    board: &'a Board,
    ring: [[u8; 80]; 16],
    valid_col_mask: u64,
    height: u8,
    next_y: u8,
}

impl<'a> RowRing<'a> {
    fn new(board: &'a Board) -> Self {
        let dims = board.dimensions();
        let width = dims.width().into_inner();
        let height = dims.height().into_inner();
        let mut ring = [[0u8; 80]; 16];

        // Prime initial rows gy = 1..=12 (for y = 0, gy = 7, max dy = +6 => gy + 6 = 13 loaded on first step)
        for gy in 1..=12 {
            ring[gy & 15][..64].copy_from_slice(&board.sanitized_row(gy).to_array());
        }

        Self {
            board,
            ring,
            valid_col_mask: (1u64 << width) - 1,
            height,
            next_y: 0,
        }
    }

    fn load_next_row(&mut self) -> Option<u8> {
        if self.next_y >= self.height {
            return None;
        }
        let y = self.next_y;
        self.next_y += 1;
        let gy = usize::from(y) + HALO;
        let load_gy = gy + 6;
        self.ring[load_gy & 15][..64].copy_from_slice(&self.board.sanitized_row(load_gy).to_array());
        Some(y)
    }

    fn eval_pattern<const MAX_TERMS: usize>(&self, pattern: &CompiledPattern<MAX_TERMS>, y: u8) -> u64 {
        if !pattern.is_satisfiable() {
            return 0;
        }
        let terms = pattern.terms();
        if terms.is_empty() {
            return self.valid_col_mask;
        }

        let gy = usize::from(y) + HALO;
        let first = terms[0];
        let mut acc = self.eval_term(gy, first.dx, first.dy, first.op);
        if !acc.any() {
            return 0;
        }

        for term in &terms[1..] {
            acc &= self.eval_term(gy, term.dx, term.dy, term.op);
            if !acc.any() {
                return 0;
            }
        }

        acc.to_bitmask() & self.valid_col_mask
    }

    #[inline]
    fn eval_term(&self, gy: usize, dx: i8, dy: i8, op: crate::pattern::predicate::PredicateOp) -> Mask<i8, 64> {
        let row_idx = gy.checked_add_signed(isize::from(dy)).expect("dy in -6..=+6") & 15;
        let col_start = usize::try_from(7 + i16::from(dx)).expect("7 + dx in 1..=13");
        let vec = Simd::<u8, 64>::from_slice(&self.ring[row_idx][col_start..col_start + 64]);
        eval_op(op, vec)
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
pub struct ScanMatches<'a, const MAX_TERMS: usize = 49> {
    pattern: &'a CompiledPattern<MAX_TERMS>,
    ring: RowRing<'a>,
    current_y: u8,
    current_bits: u64,
}

impl<'a, const MAX_TERMS: usize> ScanMatches<'a, MAX_TERMS> {
    pub(crate) fn new(pattern: &'a CompiledPattern<MAX_TERMS>, board: &'a Board) -> Self {
        Self {
            pattern,
            ring: RowRing::new(board),
            current_y: 0,
            current_bits: 0,
        }
    }
}

impl<const MAX_TERMS: usize> Iterator for ScanMatches<'_, MAX_TERMS> {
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
            self.current_bits = self.ring.eval_pattern(self.pattern, y);
        }
    }
}

/// Streaming iterator yielding [`PatternMatch`]es for a [`CompiledPatternSet`]
#[derive(Debug)]
pub struct SetScanMatches<'a, const MAX_PATTERNS: usize = 16, const MAX_TERMS: usize = 49> {
    set: &'a CompiledPatternSet<MAX_PATTERNS, MAX_TERMS>,
    ring: RowRing<'a>,
    current_y: u8,
    pattern_idx: usize,
    current_bits: u64,
    row_loaded: bool,
}

impl<'a, const MAX_PATTERNS: usize, const MAX_TERMS: usize> SetScanMatches<'a, MAX_PATTERNS, MAX_TERMS> {
    pub(crate) fn new(set: &'a CompiledPatternSet<MAX_PATTERNS, MAX_TERMS>, board: &'a Board) -> Self {
        Self {
            set,
            ring: RowRing::new(board),
            current_y: 0,
            pattern_idx: 0,
            current_bits: 0,
            row_loaded: false,
        }
    }
}

impl<const MAX_PATTERNS: usize, const MAX_TERMS: usize> Iterator for SetScanMatches<'_, MAX_PATTERNS, MAX_TERMS> {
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

            if let Some(pattern) = self.set.get(self.pattern_idx) {
                self.current_bits = self.ring.eval_pattern(pattern, self.current_y);
            }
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
        Self {
            set,
            ring: RowRing::new(board),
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

            self.current_bits = self
                .ring
                .eval_pattern(&self.set.patterns()[self.pattern_idx], self.current_y);
        }
    }
}

impl core::fmt::Debug for RowRing<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("RowRing")
            .field("valid_col_mask", &self.valid_col_mask)
            .field("height", &self.height)
            .field("next_y", &self.next_y)
            .finish_non_exhaustive()
    }
}
