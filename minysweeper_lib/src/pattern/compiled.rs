//! Compiled SIMD patterns and pattern sets

use crate::{
    board::{Board, Coord},
    pattern::{
        error::PatternError,
        pattern::{DynamicPattern, Pattern, PatternAnchor},
        predicate::{CellPredicate, PredicateOp},
        scan::{DynamicSetScanMatches, ScanMatches, SetScanMatches},
    },
};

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
pub struct CompiledPattern<const MAX_TERMS: usize = 49> {
    terms: [PatternTerm; MAX_TERMS],
    term_count: u8,
    satisfiable: bool,
}

const EMPTY_TERM: PatternTerm = PatternTerm {
    dx: 0,
    dy: 0,
    op: PredicateOp::Exact(0),
};

impl CompiledPattern<49> {
    /// Compiles a `const` [`Pattern`] into a [`CompiledPattern`]
    #[must_use]
    pub const fn compile<const W: usize, const H: usize>(pattern: &Pattern<W, H>) -> Self {
        let mut grid = [[CellPredicate::ANY; 7]; 7];
        let src = pattern.cells();
        let mut y = 0usize;
        while y < H {
            let mut x = 0usize;
            while x < W {
                grid[y][x] = src[y][x];
                x += 1;
            }
            y += 1;
        }
        Self::compile_raw(&grid, W, H, pattern.anchor())
    }
}

impl<const MAX_TERMS: usize> CompiledPattern<MAX_TERMS> {
    pub(crate) const fn compile_raw(
        cells: &[[CellPredicate; 7]; 7],
        width: usize,
        height: usize,
        anchor: PatternAnchor,
    ) -> Self {
        let mut terms = [EMPTY_TERM; MAX_TERMS];
        let mut selectivities = [0u16; MAX_TERMS];
        let mut count = 0usize;

        let mut y = 0usize;
        while y < height {
            let mut x = 0usize;
            while x < width {
                let pred = cells[y][x];
                if pred.bits() == CellPredicate::NONE.bits() {
                    return Self {
                        terms,
                        term_count: 0,
                        satisfiable: false,
                    };
                }
                if pred.bits() != CellPredicate::ANY.bits() {
                    assert!(count < MAX_TERMS, "compiled pattern exceeded MAX_TERMS");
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
                    let term = PatternTerm {
                        dx,
                        dy,
                        op: PredicateOp::from_predicate(pred),
                    };
                    #[allow(clippy::cast_possible_truncation, reason = "popcount <= 13")]
                    let sel = pred.bits().count_ones() as u16;

                    // Insertion sort by selectivity (rarest state first)
                    let mut pos = count;
                    while pos > 0 && selectivities[pos - 1] > sel {
                        terms[pos] = terms[pos - 1];
                        selectivities[pos] = selectivities[pos - 1];
                        pos -= 1;
                    }
                    terms[pos] = term;
                    selectivities[pos] = sel;
                    count += 1;
                }
                x += 1;
            }
            y += 1;
        }

        #[allow(clippy::cast_possible_truncation, reason = "count <= MAX_TERMS <= 49")]
        Self {
            terms,
            term_count: count as u8,
            satisfiable: true,
        }
    }

    /// Compiles a [`DynamicPattern`] into a [`CompiledPattern`]
    ///
    /// # Errors
    ///
    /// Returns [`PatternError::TooManyTerms`] if active terms exceed `MAX_TERMS`
    pub fn try_compile(pattern: &DynamicPattern) -> Result<Self, PatternError> {
        let w = usize::from(pattern.width().into_inner());
        let h = usize::from(pattern.height().into_inner());
        let cells = pattern.raw_cells();

        let active_terms = cells[..h]
            .iter()
            .flat_map(|row| row[..w].iter())
            .filter(|pred| pred.bits() != CellPredicate::ANY.bits())
            .count();

        if active_terms > MAX_TERMS {
            return Err(PatternError::TooManyTerms {
                count: active_terms,
                max: MAX_TERMS,
            });
        }

        Ok(Self::compile_raw(cells, w, h, pattern.anchor()))
    }

    /// Returns `false` if any cell predicate was [`CellPredicate::NONE`](crate::pattern::CellPredicate::NONE)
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
    pub fn terms(&self) -> &[PatternTerm] {
        &self.terms[..self.term_count()]
    }

    /// Streams all matching anchor coordinates in `board`
    #[must_use]
    pub fn scan<'a>(&'a self, board: &'a Board) -> ScanMatches<'a, MAX_TERMS> {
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

/// Fixed-capacity set of [`CompiledPattern`]s scanned in a single shared row pass
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CompiledPatternSet<const MAX_PATTERNS: usize = 16, const MAX_TERMS: usize = 49> {
    patterns: [Option<CompiledPattern<MAX_TERMS>>; MAX_PATTERNS],
    len: usize,
}

impl<const MAX_PATTERNS: usize, const MAX_TERMS: usize> Default for CompiledPatternSet<MAX_PATTERNS, MAX_TERMS> {
    fn default() -> Self {
        Self::new()
    }
}

impl<const MAX_PATTERNS: usize, const MAX_TERMS: usize> CompiledPatternSet<MAX_PATTERNS, MAX_TERMS> {
    /// Creates an empty [`CompiledPatternSet`]
    #[must_use]
    pub const fn new() -> Self {
        Self {
            patterns: [None; MAX_PATTERNS],
            len: 0,
        }
    }

    /// Creates a [`CompiledPatternSet`] from a fixed array of compiled patterns
    ///
    /// # Panics
    ///
    /// Panics at compile time or runtime if `N > MAX_PATTERNS`
    #[must_use]
    pub const fn from_patterns<const N: usize>(patterns: [CompiledPattern<MAX_TERMS>; N]) -> Self {
        assert!(N <= MAX_PATTERNS, "pattern count exceeds MAX_PATTERNS");
        let mut out = [None; MAX_PATTERNS];
        let mut i = 0usize;
        while i < N {
            out[i] = Some(patterns[i]);
            i += 1;
        }
        Self { patterns: out, len: N }
    }

    pub(crate) const fn with_dedup(mut self, pattern: CompiledPattern<MAX_TERMS>) -> Self {
        let mut i = 0usize;
        while i < self.len {
            if let Some(existing) = &self.patterns[i]
                && patterns_eq(existing, &pattern)
            {
                return self;
            }
            i += 1;
        }
        assert!(self.len < MAX_PATTERNS, "pattern set exceeded MAX_PATTERNS");
        self.patterns[self.len] = Some(pattern);
        self.len += 1;
        self
    }

    /// Appends a compiled pattern to the set
    ///
    /// # Errors
    ///
    /// Returns [`PatternError::TooManyPatterns`] if the set is already at capacity
    pub fn push(&mut self, pattern: CompiledPattern<MAX_TERMS>) -> Result<(), PatternError> {
        if self.len >= MAX_PATTERNS {
            return Err(PatternError::TooManyPatterns {
                count: self.len + 1,
                max: MAX_PATTERNS,
            });
        }
        self.patterns[self.len] = Some(pattern);
        self.len += 1;
        Ok(())
    }

    /// Returns the pattern at `index`, if present
    #[must_use]
    pub const fn get(&self, index: usize) -> Option<&CompiledPattern<MAX_TERMS>> {
        if index < self.len {
            self.patterns[index].as_ref()
        } else {
            None
        }
    }

    /// Returns the number of patterns in the set
    #[must_use]
    pub const fn len(&self) -> usize {
        self.len
    }

    /// Returns `true` if the set contains no patterns
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Streams all [`PatternMatch`]es across the set in a single shared row pass
    #[must_use]
    pub fn scan<'a>(&'a self, board: &'a Board) -> SetScanMatches<'a, MAX_PATTERNS, MAX_TERMS> {
        SetScanMatches::new(self, board)
    }
}

/// `Vec`-backed pattern set for large rulebooks
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DynamicPatternSet {
    patterns: Vec<CompiledPattern>,
}

impl DynamicPatternSet {
    /// Creates an empty [`DynamicPatternSet`]
    #[must_use]
    pub const fn new() -> Self {
        Self { patterns: Vec::new() }
    }

    /// Appends a compiled pattern to the set
    pub fn push(&mut self, pattern: CompiledPattern) {
        self.patterns.push(pattern);
    }

    /// Returns the compiled patterns slice
    #[must_use]
    pub fn patterns(&self) -> &[CompiledPattern] {
        &self.patterns
    }

    /// Returns the number of patterns in the set
    #[must_use]
    pub const fn len(&self) -> usize {
        self.patterns.len()
    }

    /// Returns `true` if the set contains no patterns
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.patterns.is_empty()
    }

    /// Streams all [`PatternMatch`]es across the set in a single shared row pass
    #[must_use]
    pub fn scan<'a>(&'a self, board: &'a Board) -> DynamicSetScanMatches<'a> {
        DynamicSetScanMatches::new(self, board)
    }
}

const fn patterns_eq<const MAX_TERMS: usize>(
    left: &CompiledPattern<MAX_TERMS>,
    right: &CompiledPattern<MAX_TERMS>,
) -> bool {
    if left.satisfiable != right.satisfiable || left.term_count != right.term_count {
        return false;
    }
    let mut i = 0usize;
    let count = left.term_count as usize;
    while i < count {
        let a = left.terms[i];
        let b = right.terms[i];
        if a.dx != b.dx || a.dy != b.dy || !ops_eq(a.op, b.op) {
            return false;
        }
        i += 1;
    }
    true
}

const fn ops_eq(a: PredicateOp, b: PredicateOp) -> bool {
    match (a, b) {
        (PredicateOp::Exact(x), PredicateOp::Exact(y))
        | (PredicateOp::AtMost(x), PredicateOp::AtMost(y))
        | (PredicateOp::AtLeast(x), PredicateOp::AtLeast(y))
        | (PredicateOp::NotExact(x), PredicateOp::NotExact(y)) => x == y,
        (PredicateOp::Range { lo: l1, len: n1 }, PredicateOp::Range { lo: l2, len: n2 }) => l1 == l2 && n1 == n2,
        (PredicateOp::MultiRange { count: c1, ranges: r1 }, PredicateOp::MultiRange { count: c2, ranges: r2 }) => {
            if c1 != c2 {
                return false;
            }
            let mut i = 0usize;
            while i < c1 as usize {
                if r1[i].0 != r2[i].0 || r1[i].1 != r2[i].1 {
                    return false;
                }
                i += 1;
            }
            true
        }
        _ => false,
    }
}
