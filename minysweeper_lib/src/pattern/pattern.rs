//! Bounded `1..=7 × 1..=7` compile-time and dynamic pattern definitions

use std::str::FromStr;

use nutype::nutype;

use crate::{
    board::MineCount,
    pattern::{
        compiled::{CompiledPattern, CompiledPatternSet},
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

/// Compile-time sized `W × H` pattern (`1 <= W <= 7`, `1 <= H <= 7`)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Pattern<const W: usize, const H: usize> {
    cells: [[CellPredicate; W]; H],
    anchor: PatternAnchor,
}

impl<const W: usize, const H: usize> Pattern<W, H> {
    /// Creates a `const` pattern from a `W × H` predicate grid and anchor
    ///
    /// # Panics
    ///
    /// Panics at compile time or runtime if `W` or `H` is outside `1..=7` or `anchor` is out of bounds
    #[must_use]
    pub const fn new(cells: [[CellPredicate; W]; H], anchor: PatternAnchor) -> Self {
        assert!(W >= 1 && W <= 7, "pattern width must be 1..=7");
        assert!(H >= 1 && H <= 7, "pattern height must be 1..=7");
        assert!((anchor.x as usize) < W, "anchor x out of bounds");
        assert!((anchor.y as usize) < H, "anchor y out of bounds");
        Self { cells, anchor }
    }

    /// Parses a `const` pattern from `H` ASCII rows of length `W`
    ///
    /// # Errors
    ///
    /// Returns [`ParsePatternError`] if any row has the wrong width or contains an invalid character
    ///
    /// # Panics
    ///
    /// Panics at compile time or runtime if `W` or `H` is outside `1..=7` or `anchor` is out of bounds
    pub const fn from_ascii(rows: [&str; H], anchor: PatternAnchor) -> Result<Self, ParsePatternError> {
        assert!(W >= 1 && W <= 7, "pattern width must be 1..=7");
        assert!(H >= 1 && H <= 7, "pattern height must be 1..=7");
        assert!((anchor.x as usize) < W, "anchor x out of bounds");
        assert!((anchor.y as usize) < H, "anchor y out of bounds");

        let mut cells = [[CellPredicate::ANY; W]; H];
        let mut y = 0usize;
        while y < H {
            let bytes = rows[y].as_bytes();
            if bytes.len() != W {
                return Err(ParsePatternError::InconsistentRowWidth {
                    row: y,
                    expected: W,
                    actual: bytes.len(),
                });
            }
            let mut x = 0usize;
            while x < W {
                let Some(pred) = parse_ascii_byte(bytes[x]) else {
                    return Err(ParsePatternError::InvalidChar {
                        row: y,
                        col: x,
                        ch: bytes[x] as char,
                    });
                };
                cells[y][x] = pred;
                x += 1;
            }
            y += 1;
        }
        Ok(Self { cells, anchor })
    }

    /// Returns the anchor coordinate within this pattern
    #[must_use]
    pub const fn anchor(&self) -> PatternAnchor {
        self.anchor
    }

    /// Returns the cell predicate grid
    #[must_use]
    pub const fn cells(&self) -> &[[CellPredicate; W]; H] {
        &self.cells
    }

    /// Expands and deduplicates the dihedral (`D_4`) symmetries into a [`CompiledPatternSet`]
    #[must_use]
    pub const fn symmetries(&self) -> CompiledPatternSet<8> {
        let mut set = CompiledPatternSet::new();
        let mut t = 0u8;
        while t < 8 {
            let mut grid = [[CellPredicate::ANY; 7]; 7];
            let (tw, th) = if t < 4 { (W, H) } else { (H, W) };
            let (ax, ay) = transform_coord(self.anchor.x as usize, self.anchor.y as usize, W, H, t);

            let mut y = 0usize;
            while y < H {
                let mut x = 0usize;
                while x < W {
                    let (nx, ny) = transform_coord(x, y, W, H, t);
                    grid[ny][nx] = self.cells[y][x];
                    x += 1;
                }
                y += 1;
            }

            #[allow(clippy::cast_possible_truncation, reason = "tw, th, ax, ay are <= 7")]
            let compiled = CompiledPattern::compile_raw(&grid, tw, th, PatternAnchor::new(ax as u8, ay as u8));
            set = set.with_dedup(compiled);
            t += 1;
        }
        set
    }
}

/// Runtime-sized `1..=7 × 1..=7` pattern validated at construction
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
    pub fn new(
        width: PatternDim,
        height: PatternDim,
        anchor: PatternAnchor,
        cells: [[CellPredicate; 7]; 7],
    ) -> Result<Self, PatternError> {
        if anchor.x >= width.into_inner() || anchor.y >= height.into_inner() {
            return Err(PatternError::AnchorOutOfBounds {
                anchor: (anchor.x, anchor.y),
                width: width.into_inner(),
                height: height.into_inner(),
            });
        }
        Ok(Self {
            width,
            height,
            anchor,
            cells,
        })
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
    pub fn cell(&self, x: u8, y: u8) -> CellPredicate {
        if x < self.width.into_inner() && y < self.height.into_inner() {
            self.cells[usize::from(y)][usize::from(x)]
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
        let w = usize::from(self.width.into_inner());
        let h = usize::from(self.height.into_inner());
        let ax = usize::from(self.anchor.x);
        let ay = usize::from(self.anchor.y);

        let mut out = [*self; 8];
        let mut count = 0usize;

        for t in 0u8..8 {
            let mut grid = [[CellPredicate::ANY; 7]; 7];
            let (tw, th) = if t < 4 { (w, h) } else { (h, w) };
            let (nax, nay) = transform_coord(ax, ay, w, h, t);

            for (y, row) in self.cells[..h].iter().enumerate() {
                for (x, &pred) in row[..w].iter().enumerate() {
                    let (nx, ny) = transform_coord(x, y, w, h, t);
                    grid[ny][nx] = pred;
                }
            }

            let candidate = Self {
                width: PatternDim::try_new(u8::try_from(tw).expect("tw <= 7")).expect("1..=7"),
                height: PatternDim::try_new(u8::try_from(th).expect("th <= 7")).expect("1..=7"),
                anchor: PatternAnchor::new(u8::try_from(nax).expect("nax < 7"), u8::try_from(nay).expect("nay < 7")),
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

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let lines: Vec<&str> = s.lines().collect();
        if lines.is_empty() {
            return Err(ParsePatternError::EmptyInput.into());
        }

        let height = lines.len();
        let width = lines[0].len();
        if !(1..=7).contains(&width) || !(1..=7).contains(&height) {
            return Err(PatternError::InvalidDimensions { width, height });
        }

        let mut cells = [[CellPredicate::ANY; 7]; 7];
        for (y, line) in lines.iter().enumerate() {
            if line.len() != width {
                return Err(ParsePatternError::InconsistentRowWidth {
                    row: y,
                    expected: width,
                    actual: line.len(),
                }
                .into());
            }
            for (x, ch) in line.chars().enumerate() {
                let pred = u8::try_from(ch)
                    .ok()
                    .and_then(parse_ascii_byte)
                    .ok_or(ParsePatternError::InvalidChar { row: y, col: x, ch })?;
                cells[y][x] = pred;
            }
        }

        let w_dim = PatternDim::try_new(u8::try_from(width).expect("1..=7")).expect("1..=7");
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
