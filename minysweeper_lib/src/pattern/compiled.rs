//! Compiled SIMD patterns and flat-packed pattern sets

use crate::{
    board::{Board, Coord},
    pattern::{
        pattern::{DynamicPattern, PatternAnchor},
        predicate::{CellPredicate, PredicateOp},
        scan::{DynamicSetScanMatches, ScanMatches},
    },
};

const MAX_PATTERN_TERMS: usize = 49;

/// Single active non-wildcard term in a [`CompiledPattern`]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PatternTerm {
    /// Horizontal offset relative to the anchor (`-6..=+6`)
    pub dx: i8,
    /// Vertical offset relative to the anchor (`-6..=+6`)
    pub dy: i8,
    /// Lowered SIMD predicate operation
    pub op: PredicateOp,
}

/// Selectivity-ordered, wildcard-stripped pattern ready for whole-row SIMD scanning
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CompiledPattern {
    terms: [PatternTerm; MAX_PATTERN_TERMS],
    term_count: u8,
    min_dy: i8,
    max_dy: i8,
    satisfiable: bool,
}

const EMPTY_TERM: PatternTerm = PatternTerm {
    dx: 0,
    dy: 0,
    op: PredicateOp::Exact(0),
};

impl CompiledPattern {
    const UNSATISFIABLE: Self = Self {
        terms: [EMPTY_TERM; MAX_PATTERN_TERMS],
        term_count: 0,
        min_dy: 0,
        max_dy: 0,
        satisfiable: false,
    };

    /// Compiles a [`DynamicPattern`] into a [`CompiledPattern`]
    #[must_use]
    pub const fn compile(pattern: &DynamicPattern) -> Self {
        Self::compile_raw(
            pattern.raw_cells(),
            pattern.width().into_inner() as usize,
            pattern.height().into_inner() as usize,
            pattern.anchor(),
        )
    }

    pub(crate) const fn compile_raw(
        cells: &[[CellPredicate; 7]; 7],
        width: usize,
        height: usize,
        anchor: PatternAnchor,
    ) -> Self {
        let mut terms = [EMPTY_TERM; MAX_PATTERN_TERMS];
        let mut selectivities = [0u16; MAX_PATTERN_TERMS];
        let mut count = 0usize;
        let mut min_dy = i8::MAX;
        let mut max_dy = i8::MIN;

        let mut y = 0usize;
        while y < height {
            let mut x = 0usize;
            while x < width {
                let pred = cells[y][x];
                if pred.bits() == CellPredicate::NONE.bits() {
                    return Self::UNSATISFIABLE;
                }
                if pred.bits() != CellPredicate::ANY.bits() {
                    #[allow(
                        clippy::cast_possible_truncation,
                        clippy::cast_possible_wrap,
                        reason = "x, y, anchor < 7"
                    )]
                    let dx = (x as i8) - (anchor.x as i8);
                    #[allow(
                        clippy::cast_possible_truncation,
                        clippy::cast_possible_wrap,
                        reason = "x, y, anchor < 7"
                    )]
                    let dy = (y as i8) - (anchor.y as i8);
                    if dy < min_dy {
                        min_dy = dy;
                    }
                    if dy > max_dy {
                        max_dy = dy;
                    }
                    let term = PatternTerm {
                        dx,
                        dy,
                        op: PredicateOp::from_predicate(pred),
                    };
                    #[allow(clippy::cast_possible_truncation, reason = "popcount <= 13")]
                    let sort_key = ((pred.bits().count_ones() as u16) << 4) | rarity_rank(pred);

                    // Insertion sort by selectivity (rarest state first)
                    let mut pos = count;
                    while pos > 0 && selectivities[pos - 1] > sort_key {
                        terms[pos] = terms[pos - 1];
                        selectivities[pos] = selectivities[pos - 1];
                        pos -= 1;
                    }
                    terms[pos] = term;
                    selectivities[pos] = sort_key;
                    count += 1;
                }
                x += 1;
            }
            y += 1;
        }

        if count == 0 {
            min_dy = 0;
            max_dy = 0;
        }

        #[allow(clippy::cast_possible_truncation, reason = "count <= 49")]
        Self {
            terms,
            term_count: count as u8,
            min_dy,
            max_dy,
            satisfiable: true,
        }
    }

    /// Returns `false` if any cell predicate was [`CellPredicate::NONE`]
    #[must_use]
    pub const fn is_satisfiable(&self) -> bool {
        self.satisfiable
    }

    /// Returns the number of active non-wildcard terms
    #[must_use]
    pub const fn term_count(&self) -> usize {
        self.term_count as usize
    }

    /// Returns the active selectivity-ordered terms
    #[must_use]
    pub const fn terms(&self) -> &[PatternTerm] {
        self.terms.split_at(self.term_count()).0
    }

    pub(crate) const fn dy_bounds(&self) -> (i8, i8) {
        if self.satisfiable && self.term_count > 0 {
            (self.min_dy, self.max_dy)
        } else {
            (0, 0)
        }
    }

    /// Streams all matching anchor coordinates in `board`
    #[must_use]
    pub fn scan<'a>(&'a self, board: &'a Board) -> ScanMatches<'a> {
        ScanMatches::new(self, board)
    }

    /// Returns `true` if at least one match exists in `board`
    #[must_use]
    pub fn contains_match(&self, board: &Board) -> bool {
        self.scan(board).next().is_some()
    }

    /// Counts all matching anchor coordinates in `board`
    #[must_use]
    pub fn count_matches(&self, board: &Board) -> usize {
        self.scan(board).count()
    }
}

/// Match emitted when scanning a pattern set
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PatternMatch {
    /// Index of the matching pattern in the set
    pub pattern_index: usize,
    /// Anchor coordinate where the pattern matched
    pub coord: Coord,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PatternEntry {
    term_start: u32,
    term_len: u8,
    satisfiable: bool,
}

/// Contiguously packed dynamic set of compiled patterns scanned in one shared row pass
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DynamicPatternSet {
    terms: Vec<PatternTerm>,
    entries: Vec<PatternEntry>,
    min_dy: i8,
    max_dy: i8,
}

impl Default for DynamicPatternSet {
    fn default() -> Self {
        Self::new()
    }
}

impl DynamicPatternSet {
    /// Creates an empty [`DynamicPatternSet`]
    #[must_use]
    pub const fn new() -> Self {
        Self {
            terms: Vec::new(),
            entries: Vec::new(),
            min_dy: i8::MAX,
            max_dy: i8::MIN,
        }
    }

    /// Creates an empty [`DynamicPatternSet`] pre-allocated for the given pattern and term counts
    #[must_use]
    pub fn with_capacity(pattern_capacity: usize, term_capacity: usize) -> Self {
        Self {
            terms: Vec::with_capacity(term_capacity),
            entries: Vec::with_capacity(pattern_capacity),
            min_dy: i8::MAX,
            max_dy: i8::MIN,
        }
    }

    /// Appends a [`CompiledPattern`] to the set
    ///
    /// # Panics
    ///
    /// Panics only if the flat term table exceeds `u32::MAX` entries
    pub fn push(&mut self, pattern: &CompiledPattern) {
        let term_start = u32::try_from(self.terms.len()).expect("DynamicPatternSet term count fits in u32");
        let terms = pattern.terms();
        if pattern.is_satisfiable() && !terms.is_empty() {
            let (p_min, p_max) = pattern.dy_bounds();
            self.min_dy = self.min_dy.min(p_min);
            self.max_dy = self.max_dy.max(p_max);
            self.terms.extend_from_slice(terms);
        }
        self.entries.push(PatternEntry {
            term_start,
            term_len: if pattern.is_satisfiable() {
                u8::try_from(terms.len()).expect("pattern has <= 49 terms")
            } else {
                0
            },
            satisfiable: pattern.is_satisfiable(),
        });
    }

    /// Shrinks internal storage to fit the currently stored patterns and terms
    pub fn shrink_to_fit(&mut self) {
        self.terms.shrink_to_fit();
        self.entries.shrink_to_fit();
    }

    /// Returns the number of stored patterns
    #[must_use]
    pub const fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns `true` if the set contains no patterns
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Returns `(satisfiable, terms)` for the pattern at `index`
    #[must_use]
    pub fn pattern_entry(&self, index: usize) -> Option<(bool, &[PatternTerm])> {
        let entry = self.entries.get(index)?;
        let start = entry.term_start as usize;
        let end = start + usize::from(entry.term_len);
        Some((entry.satisfiable, &self.terms[start..end]))
    }

    pub(crate) const fn dy_bounds(&self) -> (i8, i8) {
        if self.min_dy <= self.max_dy {
            (self.min_dy, self.max_dy)
        } else {
            (0, 0)
        }
    }

    /// Streams all [`PatternMatch`]es across the set in a single shared row pass
    #[must_use]
    pub fn scan<'a>(&'a self, board: &'a Board) -> DynamicSetScanMatches<'a> {
        DynamicSetScanMatches::new(self, board)
    }
}

const fn rarity_rank(pred: CellPredicate) -> u16 {
    let bits = pred.bits();
    if (bits & (1 << 8)) != 0 {
        0
    } else if (bits & (1 << 7)) != 0 {
        1
    } else if (bits & (1 << 6)) != 0 {
        2
    } else if (bits & (1 << 5)) != 0 {
        3
    } else if (bits & (1 << 4)) != 0 {
        4
    } else if (bits & (1 << 3)) != 0 {
        5
    } else if (bits & (1 << 11)) != 0 {
        6
    } else if (bits & (1 << 12)) != 0 {
        7
    } else if (bits & (1 << 2)) != 0 {
        8
    } else if (bits & (1 << 1)) != 0 {
        9
    } else if (bits & (1 << 9)) != 0 {
        10
    } else if (bits & (1 << 0)) != 0 {
        11
    } else {
        12
    }
}
