//! Pattern-driven action rules and SIMD-accelerated built-in rules

use std::{
    simd::{
        Mask, Select, Simd,
        cmp::{SimdPartialEq, SimdPartialOrd},
    },
    str::FromStr,
};

use crate::{
    board::{
        Board, CellAction, CellMark, Coord, CoordX, CoordY, GameStatus, HALO, MAX_PLAYABLE_CELLS, PlayerCell,
        StepOutcome,
    },
    pattern::{
        compiled::{CompiledPattern, DynamicPatternSet},
        error::PatternError,
        pattern::{DynamicPattern, PatternAnchor, PatternDim, transform_coord},
        predicate::CellPredicate,
    },
};

/// Action a matched pattern cell can apply to the board
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RuleAction {
    /// Reveal the target cell
    Reveal,
    /// Flag the target cell
    Flag,
    /// Mark the target cell with a question mark
    Question,
    /// Clear any mark on the target cell
    Unmark,
}

impl From<RuleAction> for CellAction {
    fn from(action: RuleAction) -> Self {
        match action {
            RuleAction::Reveal => Self::Reveal,
            RuleAction::Flag => Self::SetMark(CellMark::Flagged),
            RuleAction::Question => Self::SetMark(CellMark::Question),
            RuleAction::Unmark => Self::SetMark(CellMark::Unmarked),
        }
    }
}

/// A single pending or matched rule application on the board
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleMatch {
    /// Matched anchor coordinate
    pub anchor: Coord,
    /// All board coordinates belonging to the matched pattern footprint
    pub matched_cells: Vec<Coord>,
    /// Target cell actions triggered by this match
    pub actions: Vec<(Coord, CellAction)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct FootprintCell {
    dx: i8,
    dy: i8,
    action: Option<RuleAction>,
}

/// User-defined `1..=7 × 1..=7` pattern rule with implicit `D_4` rotation/reflection
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PatternRule {
    name: Box<str>,
    pattern: DynamicPattern,
    targets: [[Option<RuleAction>; 7]; 7],
    has_targets: bool,
    compiled_symmetries: DynamicPatternSet,
    footprint_cells: Box<[FootprintCell]>,
    footprint_ranges: [(u16, u16); 8],
}

impl PatternRule {
    /// Creates a [`PatternRule`] from a name, bounded [`DynamicPattern`], and per-cell target actions
    ///
    /// # Errors
    ///
    /// Returns [`PatternError`] if compilation fails
    ///
    /// # Panics
    ///
    /// Panics only if internal `1..=7` pattern invariants are violated
    pub fn new(
        name: impl Into<String>,
        pattern: DynamicPattern,
        mut targets: [[Option<RuleAction>; 7]; 7],
    ) -> Result<Self, PatternError> {
        let width = usize::from(pattern.width().into_inner());
        let height = usize::from(pattern.height().into_inner());
        let anchor_x = usize::from(pattern.anchor().x);
        let anchor_y = usize::from(pattern.anchor().y);

        let mut has_targets = false;
        for (y, row) in targets.iter_mut().enumerate() {
            if y >= height {
                *row = [None; 7];
            } else {
                row[width..].fill(None);
                if row[..width].iter().any(Option::is_some) {
                    has_targets = true;
                }
            }
        }

        let mut compiled_symmetries = DynamicPatternSet::with_capacity(8, width * height * 8);
        let mut footprint_cells = Vec::with_capacity(width * height * 8);
        let mut footprint_ranges = [(0u16, 0u16); 8];
        let mut seen: Vec<(DynamicPattern, Vec<FootprintCell>)> = Vec::with_capacity(8);

        for transform in 0u8..8 {
            let mut grid = [[CellPredicate::ANY; 7]; 7];
            let (transformed_w, transformed_h) = if transform < 4 {
                (width, height)
            } else {
                (height, width)
            };
            let (new_anchor_col, new_anchor_row) = transform_coord(anchor_x, anchor_y, width, height, transform);
            let mut footprint = Vec::with_capacity(width * height);

            for (y, target_row) in targets.iter().enumerate().take(height) {
                for (x, &action) in target_row.iter().enumerate().take(width) {
                    let (nx, ny) = transform_coord(x, y, width, height, transform);
                    let pred = pattern.cell(u8::try_from(x).expect("x < 7"), u8::try_from(y).expect("y < 7"));
                    grid[ny][nx] = pred;
                    if pred.bits() != CellPredicate::ANY.bits() || action.is_some() {
                        let dx = i8::try_from(nx).expect("nx < 7")
                            - i8::try_from(new_anchor_col).expect("new_anchor_col < 7");
                        let dy = i8::try_from(ny).expect("ny < 7")
                            - i8::try_from(new_anchor_row).expect("new_anchor_row < 7");
                        footprint.push(FootprintCell { dx, dy, action });
                    }
                }
            }
            footprint.sort_unstable();

            let candidate = DynamicPattern::new(
                PatternDim::try_new(u8::try_from(transformed_w).expect("1..=7")).expect("1..=7"),
                PatternDim::try_new(u8::try_from(transformed_h).expect("1..=7")).expect("1..=7"),
                PatternAnchor::new(
                    u8::try_from(new_anchor_col).expect("new_anchor_col < 7"),
                    u8::try_from(new_anchor_row).expect("new_anchor_row < 7"),
                ),
                grid,
            )?;

            if !seen
                .iter()
                .any(|(seen_pat, seen_fp)| *seen_pat == candidate && *seen_fp == footprint)
            {
                let sym_idx = seen.len();
                let start = u16::try_from(footprint_cells.len()).expect("8 * 49 <= 392 fits in u16");
                let len = u16::try_from(footprint.len()).expect("49 fits in u16");
                footprint_ranges[sym_idx] = (start, len);
                footprint_cells.extend_from_slice(&footprint);
                compiled_symmetries.push(&CompiledPattern::compile(&candidate));
                seen.push((candidate, footprint));
            }
        }

        compiled_symmetries.shrink_to_fit();

        Ok(Self {
            name: name.into().into_boxed_str(),
            pattern,
            targets,
            has_targets,
            compiled_symmetries,
            footprint_cells: footprint_cells.into_boxed_slice(),
            footprint_ranges,
        })
    }

    /// Returns the rule name
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Returns the underlying [`DynamicPattern`]
    #[must_use]
    pub const fn pattern(&self) -> &DynamicPattern {
        &self.pattern
    }

    /// Returns the per-cell target actions grid
    #[must_use]
    pub const fn targets(&self) -> &[[Option<RuleAction>; 7]; 7] {
        &self.targets
    }

    fn symmetry_footprint(&self, index: usize) -> &[FootprintCell] {
        let (start, len) = self.footprint_ranges[index];
        let start = usize::from(start);
        &self.footprint_cells[start..start + usize::from(len)]
    }

    /// Counts matching rule applications that have at least one pending action on `board`
    #[must_use]
    pub fn match_count(&self, board: &Board) -> usize {
        if !self.has_targets {
            return 0;
        }
        self.compiled_symmetries
            .scan(board)
            .filter(|hit| {
                self.symmetry_footprint(hit.pattern_index).iter().any(|cell| {
                    let Some(action) = cell.action else {
                        return false;
                    };
                    offset_coord(board, hit.coord, cell.dx, cell.dy)
                        .is_some_and(|target| is_action_applicable(board, target, action))
                })
            })
            .count()
    }

    /// Finds all matches (across all `D_4` symmetries) and their pending cell actions on `board`
    #[must_use]
    pub fn matches(&self, board: &Board) -> Vec<RuleMatch> {
        if !self.has_targets {
            return Vec::new();
        }
        let mut results = Vec::new();

        for hit in self.compiled_symmetries.scan(board) {
            let footprint = self.symmetry_footprint(hit.pattern_index);
            let mut matched_cells = Vec::with_capacity(footprint.len());
            let mut actions = Vec::new();

            for cell in footprint {
                let Some(target_coord) = offset_coord(board, hit.coord, cell.dx, cell.dy) else {
                    continue;
                };
                matched_cells.push(target_coord);

                if let Some(action) = cell.action
                    && is_action_applicable(board, target_coord, action)
                {
                    actions.push((target_coord, CellAction::from(action)));
                }
            }

            if !actions.is_empty() {
                results.push(RuleMatch {
                    anchor: hit.coord,
                    matched_cells,
                    actions,
                });
            }
        }

        results
    }

    /// Finds preview matches on `board`, including predicate-only patterns with no target actions
    #[must_use]
    pub fn preview_matches(&self, board: &Board) -> Vec<RuleMatch> {
        if self.has_targets {
            return self.matches(board);
        }
        let mut results = Vec::new();
        for hit in self.compiled_symmetries.scan(board) {
            let footprint = self.symmetry_footprint(hit.pattern_index);
            let matched_cells: Vec<Coord> = footprint
                .iter()
                .filter_map(|cell| offset_coord(board, hit.coord, cell.dx, cell.dy))
                .collect();
            if !matched_cells.is_empty() {
                results.push(RuleMatch {
                    anchor: hit.coord,
                    matched_cells,
                    actions: Vec::new(),
                });
            }
        }
        results
    }

    /// Applies one pass of all matching rule actions to `board`, returning the number of actions applied
    pub fn apply_once(&self, board: &mut Board) -> usize {
        if !self.has_targets {
            return 0;
        }
        let mut pending = Vec::new();
        for hit in self.compiled_symmetries.scan(board) {
            for cell in self.symmetry_footprint(hit.pattern_index) {
                if let Some(action) = cell.action
                    && let Some(target) = offset_coord(board, hit.coord, cell.dx, cell.dy)
                    && is_action_applicable(board, target, action)
                {
                    pending.push((target, CellAction::from(action)));
                }
            }
        }

        apply_unique_actions(board, &pending)
    }
}

/// Match counts across all three [`BuiltinRule`] variants computed in a single SIMD pass
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BuiltinMatchCounts {
    /// Active [`BuiltinRule::FloodFill`] match count
    pub flood_fill: usize,
    /// Active [`BuiltinRule::Chord`] match count
    pub chord: usize,
    /// Active [`BuiltinRule::FlagClearMines`] match count
    pub flag_clear_mines: usize,
}

/// Built-in pattern rules for flood-filling, chording, and flagging clear mines
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum BuiltinRule {
    /// `1×1` rule matching revealed `0` cells and revealing all clickable neighbors
    FloodFill,
    /// `3×3` rule matching revealed `1..=7` cells whose adjacent flag count matches the clue
    Chord,
    /// `3×3` rule matching revealed `1..=8` cells whose total hidden neighbors equal the clue
    FlagClearMines,
}

/// Returns standard deductive Minesweeper patterns (`1-2-1`, `1-2-2-1`, `1-2`, `1-1`)
///
/// # Panics
///
/// Panics only if built-in static ASCII patterns are invalid
#[must_use]
pub fn standard_patterns() -> Vec<PatternRule> {
    struct Spec {
        name: &'static str,
        ascii: &'static str,
        actions: &'static [(usize, usize, RuleAction)],
    }

    let specs = [
        Spec {
            name: "1-2-1",
            ascii: "WWWWW\nW121W\nWCCCW",
            actions: &[
                (1, 2, RuleAction::Flag),
                (2, 2, RuleAction::Reveal),
                (3, 2, RuleAction::Flag),
            ],
        },
        Spec {
            name: "1-2-2-1",
            ascii: "WWWWWW\nW1221W\nWCCCCW",
            actions: &[
                (1, 2, RuleAction::Reveal),
                (2, 2, RuleAction::Flag),
                (3, 2, RuleAction::Flag),
                (4, 2, RuleAction::Reveal),
            ],
        },
        Spec {
            name: "1-2",
            ascii: "WWWW\nW12W\nWCCC",
            actions: &[(3, 2, RuleAction::Flag)],
        },
        Spec {
            name: "1-1",
            ascii: "WWWW\nW11W\nWCCC",
            actions: &[(3, 2, RuleAction::Reveal)],
        },
    ];

    specs
        .into_iter()
        .map(|spec| {
            let pattern = DynamicPattern::from_str(spec.ascii).expect("valid static pattern");
            let mut targets = [[None; 7]; 7];
            for &(x, y, action) in spec.actions {
                targets[y][x] = Some(action);
            }
            PatternRule::new(spec.name, pattern, targets).expect("valid static rule")
        })
        .collect()
}

impl BuiltinRule {
    /// Counts active anchor matches across all three built-in rules in a single SIMD pass
    #[must_use]
    pub fn match_counts(board: &Board) -> BuiltinMatchCounts {
        let dims = board.dimensions();
        let width = dims.width().into_inner();
        let height = usize::from(dims.height().into_inner());
        let valid_col_mask = (1u64 << width) - 1;

        let mut prev = row_features_all(board, HALO - 1);
        let mut cur = row_features_all(board, HALO);
        let zero = Simd::splat(0u8);
        let one = Simd::splat(1u8);
        let mut counts = BuiltinMatchCounts::default();

        for backing_row in HALO..HALO + height {
            let next = row_features_all(board, backing_row + 1);
            let clickable_neighbors = prev.click_hsum + cur.click_hsum + next.click_hsum;
            let has_clickable = clickable_neighbors.simd_gt(zero);
            let flagged_neighbors = prev.flag_hsum + cur.flag_hsum + next.flag_hsum;
            let hidden_neighbors = clickable_neighbors + flagged_neighbors;

            let flood_mask = cur.raw.simd_eq(zero) & has_clickable;
            let clue_1_to_7 = (cur.raw - one).simd_le(Simd::splat(6));
            let chord_mask = clue_1_to_7 & flagged_neighbors.simd_eq(cur.raw) & has_clickable;
            let clue_1_to_8 = (cur.raw - one).simd_le(Simd::splat(7));
            let flag_mines_mask = clue_1_to_8 & hidden_neighbors.simd_eq(cur.raw) & has_clickable;

            counts.flood_fill += ((flood_mask.to_bitmask() >> HALO) & valid_col_mask).count_ones() as usize;
            counts.chord += ((chord_mask.to_bitmask() >> HALO) & valid_col_mask).count_ones() as usize;
            counts.flag_clear_mines += ((flag_mines_mask.to_bitmask() >> HALO) & valid_col_mask).count_ones() as usize;

            prev = cur;
            cur = next;
        }

        counts
    }

    /// Counts active anchor matches for this built-in rule on `board` without heap allocations
    #[must_use]
    pub fn match_count(self, board: &Board) -> usize {
        let mut count = 0usize;
        scan_builtin_anchors(self, board, |_anchor| count += 1);
        count
    }

    /// Finds all matches and pending actions for this built-in rule on `board`
    #[must_use]
    pub fn matches(self, board: &Board) -> Vec<RuleMatch> {
        let mut out = Vec::new();
        scan_builtin_anchors(self, board, |anchor| match self {
            Self::FloodFill => {
                let actions: Vec<(Coord, CellAction)> = board
                    .neighbors(anchor)
                    .filter(|&neighbor| {
                        matches!(
                            board.player_cell(neighbor),
                            Ok(PlayerCell::Unrevealed | PlayerCell::Question)
                        )
                    })
                    .map(|neighbor| (neighbor, CellAction::Reveal))
                    .collect();

                if !actions.is_empty() {
                    let mut matched_cells = Vec::with_capacity(1 + actions.len());
                    matched_cells.push(anchor);
                    matched_cells.extend(actions.iter().map(|&(coord, _)| coord));
                    out.push(RuleMatch {
                        anchor,
                        matched_cells,
                        actions,
                    });
                }
            }
            Self::Chord | Self::FlagClearMines => {
                let target_action = if matches!(self, Self::Chord) {
                    CellAction::Reveal
                } else {
                    CellAction::SetMark(CellMark::Flagged)
                };
                let mut flagged = Vec::with_capacity(7);
                let mut actions = Vec::with_capacity(8);
                for neighbor in board.neighbors(anchor) {
                    match board.player_cell(neighbor) {
                        Ok(PlayerCell::Flagged) => flagged.push(neighbor),
                        Ok(PlayerCell::Unrevealed | PlayerCell::Question) => actions.push((neighbor, target_action)),
                        _ => {}
                    }
                }
                if !actions.is_empty() {
                    let mut matched_cells = Vec::with_capacity(1 + flagged.len() + actions.len());
                    matched_cells.push(anchor);
                    matched_cells.extend(flagged);
                    matched_cells.extend(actions.iter().map(|&(coord, _)| coord));
                    out.push(RuleMatch {
                        anchor,
                        matched_cells,
                        actions,
                    });
                }
            }
        });
        out
    }

    /// Applies one pass of this built-in rule to `board`, returning the number of actions applied
    pub fn apply_once(self, board: &mut Board) -> usize {
        let mut anchors = [Coord::default(); MAX_PLAYABLE_CELLS];
        let mut anchor_len = 0usize;
        scan_builtin_anchors(self, board, |anchor| {
            anchors[anchor_len] = anchor;
            anchor_len += 1;
        });

        let mut seen = [0u8; MAX_PLAYABLE_CELLS];
        let width = board.dimensions().width();
        let target_action = match self {
            Self::FloodFill | Self::Chord => CellAction::Reveal,
            Self::FlagClearMines => CellAction::SetMark(CellMark::Flagged),
        };
        let mask = action_bit(target_action);
        let mut applied = 0usize;

        for &anchor in &anchors[..anchor_len] {
            if !matches!(board.status(), GameStatus::Playing { .. }) {
                break;
            }
            for neighbor in board.neighbors(anchor) {
                if !matches!(
                    board.player_cell(neighbor),
                    Ok(PlayerCell::Unrevealed | PlayerCell::Question)
                ) {
                    continue;
                }
                let idx = neighbor.flat_index(width);
                if (seen[idx] & mask) != 0 {
                    continue;
                }
                seen[idx] |= mask;
                if matches!(board.apply(neighbor, target_action), Ok(StepOutcome::Updated { .. })) {
                    applied += 1;
                    if !matches!(board.status(), GameStatus::Playing { .. }) {
                        return applied;
                    }
                }
            }
        }

        applied
    }
}

#[derive(Clone, Copy)]
struct AllRowFeatures {
    raw: Simd<u8, 64>,
    click_hsum: Simd<u8, 64>,
    flag_hsum: Simd<u8, 64>,
}

#[inline]
fn horizontal_sum(indicator: Simd<u8, 64>) -> Simd<u8, 64> {
    indicator.shift_elements_right::<1>(0) + indicator + indicator.shift_elements_left::<1>(0)
}

#[inline]
fn row_features_all(board: &Board, backing_row: usize) -> AllRowFeatures {
    let raw = board.sanitized_row(backing_row);
    let zero = Simd::splat(0u8);
    let one = Simd::splat(1u8);

    let is_clickable = (raw - Simd::splat(10)).simd_le(one);
    let is_flagged = raw.simd_eq(Simd::splat(12));

    AllRowFeatures {
        raw,
        click_hsum: horizontal_sum(is_clickable.select(one, zero)),
        flag_hsum: horizontal_sum(is_flagged.select(one, zero)),
    }
}

fn scan_builtin_anchors(rule: BuiltinRule, board: &Board, mut visitor: impl FnMut(Coord)) {
    let dims = board.dimensions();
    let width = dims.width().into_inner();
    let height = usize::from(dims.height().into_inner());
    let valid_col_mask = (1u64 << width) - 1;

    let mut prev = row_features_all(board, HALO - 1);
    let mut cur = row_features_all(board, HALO);
    let zero = Simd::splat(0u8);
    let one = Simd::splat(1u8);

    for (y, backing_row) in (HALO..HALO + height).enumerate() {
        let next = row_features_all(board, backing_row + 1);
        let clickable_neighbors = prev.click_hsum + cur.click_hsum + next.click_hsum;
        let has_clickable = clickable_neighbors.simd_gt(zero);

        let anchor_mask: Mask<i8, 64> = match rule {
            BuiltinRule::FloodFill => cur.raw.simd_eq(zero) & has_clickable,
            BuiltinRule::Chord => {
                let flagged_neighbors = prev.flag_hsum + cur.flag_hsum + next.flag_hsum;
                let clue_1_to_7 = (cur.raw - one).simd_le(Simd::splat(6));
                clue_1_to_7 & flagged_neighbors.simd_eq(cur.raw) & has_clickable
            }
            BuiltinRule::FlagClearMines => {
                let flagged_neighbors = prev.flag_hsum + cur.flag_hsum + next.flag_hsum;
                let hidden_neighbors = clickable_neighbors + flagged_neighbors;
                let clue_1_to_8 = (cur.raw - one).simd_le(Simd::splat(7));
                clue_1_to_8 & hidden_neighbors.simd_eq(cur.raw) & has_clickable
            }
        };

        let mut bits = (anchor_mask.to_bitmask() >> HALO) & valid_col_mask;
        let cy = CoordY::try_new(u8::try_from(y).expect("y < 50")).expect("valid y");
        while bits != 0 {
            #[allow(clippy::cast_possible_truncation, reason = "valid_col_mask only sets bits 0..50")]
            let x = bits.trailing_zeros() as u8;
            bits &= bits - 1;
            let cx = CoordX::try_new(x).expect("x < width <= 50");
            visitor(Coord::builder().x(cx).y(cy).build());
        }

        prev = cur;
        cur = next;
    }
}

fn offset_coord(board: &Board, origin: Coord, dx: i8, dy: i8) -> Option<Coord> {
    let nx = i16::from(origin.x().into_inner()) + i16::from(dx);
    let ny = i16::from(origin.y().into_inner()) + i16::from(dy);
    let width = i16::from(board.dimensions().width().into_inner());
    let height = i16::from(board.dimensions().height().into_inner());
    if nx < 0 || ny < 0 || nx >= width || ny >= height {
        return None;
    }
    let cx = CoordX::try_new(u8::try_from(nx).ok()?).ok()?;
    let cy = CoordY::try_new(u8::try_from(ny).ok()?).ok()?;
    Some(Coord::builder().x(cx).y(cy).build())
}

fn is_action_applicable(board: &Board, coord: Coord, action: RuleAction) -> bool {
    let Ok(cell) = board.player_cell(coord) else {
        return false;
    };
    match action {
        RuleAction::Reveal | RuleAction::Flag => matches!(cell, PlayerCell::Unrevealed | PlayerCell::Question),
        RuleAction::Question => matches!(cell, PlayerCell::Unrevealed | PlayerCell::Flagged),
        RuleAction::Unmark => matches!(cell, PlayerCell::Flagged | PlayerCell::Question),
    }
}

const fn action_bit(action: CellAction) -> u8 {
    match action {
        CellAction::Reveal => 1 << 0,
        CellAction::SetMark(CellMark::Flagged) => 1 << 1,
        CellAction::SetMark(CellMark::Question) => 1 << 2,
        CellAction::SetMark(CellMark::Unmarked) => 1 << 3,
        CellAction::CycleMark => 1 << 4,
    }
}

fn apply_unique_actions(board: &mut Board, actions: &[(Coord, CellAction)]) -> usize {
    let mut seen = [0u8; MAX_PLAYABLE_CELLS];
    let width = board.dimensions().width();
    let mut applied = 0usize;

    for &(coord, action) in actions {
        if !matches!(board.status(), GameStatus::Playing { .. }) {
            break;
        }
        let idx = coord.flat_index(width);
        let bit = action_bit(action);
        if (seen[idx] & bit) != 0 {
            continue;
        }
        seen[idx] |= bit;
        if matches!(board.apply(coord, action), Ok(StepOutcome::Updated { .. })) {
            applied += 1;
        }
    }
    applied
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::{BoardHeight, BoardWidth, Dimensions, GameStatus, MineCount, TrueCell};

    fn dims(width: u8, height: u8) -> Dimensions {
        Dimensions::builder()
            .width(BoardWidth::try_new(width).unwrap())
            .height(BoardHeight::try_new(height).unwrap())
            .build()
    }

    fn coord(x: u8, y: u8) -> Coord {
        Coord::builder()
            .x(CoordX::try_new(x).unwrap())
            .y(CoordY::try_new(y).unwrap())
            .build()
    }

    #[test]
    fn test_compiled_pattern_matches_scalar_oracle_including_borders() {
        let mut board = Board::builder().dimensions(dims(7, 6)).mine_count(5).seed(19).build();
        for (c, cell) in board.true_cells().collect::<Vec<_>>() {
            if matches!(cell, TrueCell::Safe { .. }) {
                let _ = board.apply(c, CellAction::Reveal);
            }
        }

        let corner_pat = "##\n#R"
            .parse::<DynamicPattern>()
            .unwrap()
            .with_anchor(PatternAnchor::new(1, 1))
            .unwrap();
        let compiled = CompiledPattern::compile(&corner_pat);
        let hits: Vec<_> = compiled.scan(&board).collect();
        assert_eq!(hits, vec![coord(0, 0)]);

        let edge_pat = "#R"
            .parse::<DynamicPattern>()
            .unwrap()
            .with_anchor(PatternAnchor::new(1, 0))
            .unwrap();
        let (syms, sym_count) = edge_pat.symmetries();
        let mut sym_set = DynamicPatternSet::new();
        for pat in &syms[..sym_count] {
            sym_set.push(&CompiledPattern::compile(pat));
        }
        let sym_hits: Vec<_> = sym_set.scan(&board).collect();
        assert_ne!(sym_hits.len(), 0);
    }

    #[test]
    fn test_unsatisfiable_and_wildcard_only_patterns() {
        let board = Board::builder().dimensions(dims(5, 5)).mine_count(0).seed(1).build();

        let mut unsat_cells = [[CellPredicate::ANY; 7]; 7];
        unsat_cells[0][0] = CellPredicate::NONE;
        let unsat = DynamicPattern::new(
            PatternDim::try_new(2).unwrap(),
            PatternDim::try_new(2).unwrap(),
            PatternAnchor::new(0, 0),
            unsat_cells,
        )
        .unwrap();
        let compiled_unsat = CompiledPattern::compile(&unsat);
        assert!(!compiled_unsat.is_satisfiable());
        assert_eq!(compiled_unsat.count_matches(&board), 0);

        let all_wild = "**\n**"
            .parse::<DynamicPattern>()
            .unwrap()
            .with_anchor(PatternAnchor::new(1, 1))
            .unwrap();
        let compiled_wild = CompiledPattern::compile(&all_wild);
        assert!(compiled_wild.is_satisfiable());
        assert_eq!(compiled_wild.count_matches(&board), 25);

        let empty_set = DynamicPatternSet::new();
        assert_eq!(empty_set.scan(&board).count(), 0);
    }

    #[test]
    fn test_builtin_rules_match_scalar_oracle_across_states() {
        fn scalar_builtin(board: &Board, rule: BuiltinRule) -> Vec<Coord> {
            let mut hits = Vec::new();
            for (c, cell) in board.player_cells() {
                let PlayerCell::Revealed { adjacent_mines } = cell else {
                    continue;
                };
                let clue = adjacent_mines.into_inner();
                let mut clickable = 0u8;
                let mut flagged = 0u8;
                let mut hidden = 0u8;
                for n in board.neighbors(c) {
                    match board.player_cell(n).unwrap() {
                        PlayerCell::Unrevealed | PlayerCell::Question => {
                            clickable += 1;
                            hidden += 1;
                        }
                        PlayerCell::Flagged => {
                            flagged += 1;
                            hidden += 1;
                        }
                        PlayerCell::Revealed { .. } | PlayerCell::OutOfBounds => {}
                    }
                }
                let matched = match rule {
                    BuiltinRule::FloodFill => clue == 0 && clickable > 0,
                    BuiltinRule::Chord => (1..=7).contains(&clue) && flagged == clue && clickable > 0,
                    BuiltinRule::FlagClearMines => (1..=8).contains(&clue) && hidden == clue && clickable > 0,
                };
                if matched {
                    hits.push(c);
                }
            }
            hits
        }

        // Include a full 8-mine surrounded cell and edges
        let mines = [
            coord(1, 1),
            coord(2, 1),
            coord(3, 1),
            coord(1, 2),
            coord(3, 2),
            coord(1, 3),
            coord(2, 3),
            coord(3, 3),
            coord(0, 0),
        ];
        let mut board = Board::from_mines(dims(9, 9), mines).unwrap();
        for (idx, (c, cell)) in board.true_cells().collect::<Vec<_>>().into_iter().enumerate() {
            if matches!(cell, TrueCell::Safe { .. }) && idx % 3 != 0 {
                let _ = board.apply(c, CellAction::Reveal);
            } else if idx % 5 == 0 {
                let _ = board.apply(c, CellAction::SetMark(CellMark::Flagged));
            } else if idx % 7 == 0 {
                let _ = board.apply(c, CellAction::SetMark(CellMark::Question));
            }
        }

        for rule in [BuiltinRule::FloodFill, BuiltinRule::Chord, BuiltinRule::FlagClearMines] {
            let matches = rule.matches(&board);
            let actual: Vec<Coord> = matches.iter().map(|m| m.anchor).collect();
            let expected = scalar_builtin(&board, rule);
            assert_eq!(actual, expected, "mismatch for {rule:?}");
            assert_eq!(rule.match_count(&board), expected.len());
        }
    }

    #[test]
    fn test_builtin_flood_fill_and_chord() {
        let mut board = Board::builder().dimensions(dims(6, 6)).mine_count(0).seed(1).build();
        board.apply(coord(0, 0), CellAction::Reveal).unwrap();

        while BuiltinRule::FloodFill.apply_once(&mut board) > 0 {}
        assert_eq!(board.status(), GameStatus::Won);

        let mut chord_board = Board::builder().dimensions(dims(5, 5)).mine_count(1).seed(11).build();
        chord_board.apply(coord(0, 0), CellAction::Reveal).unwrap();
        let mine = chord_board
            .true_cells()
            .find_map(|(c, cell)| matches!(cell, TrueCell::Mine).then_some(c))
            .unwrap();
        chord_board.apply(mine, CellAction::SetMark(CellMark::Flagged)).unwrap();

        let adj_one = chord_board
            .true_cells()
            .find_map(|(c, cell)| {
                matches!(cell, TrueCell::Safe { adjacent_mines } if adjacent_mines.into_inner() == 1).then_some(c)
            })
            .unwrap();
        chord_board.apply(adj_one, CellAction::Reveal).unwrap();

        let applied = BuiltinRule::Chord.apply_once(&mut chord_board);
        assert!(applied > 0);
        assert_ne!(chord_board.status(), GameStatus::Lost { exploded_at: mine });
    }

    #[test]
    fn test_chord_rejects_unflagged_and_overflagged() {
        let mut board = Board::from_mines(dims(5, 5), [coord(2, 2)]).unwrap();
        board.apply(coord(1, 1), CellAction::Reveal).unwrap();

        assert_eq!(BuiltinRule::Chord.matches(&board).len(), 0);

        board
            .apply(coord(2, 2), CellAction::SetMark(CellMark::Flagged))
            .unwrap();
        let matches = BuiltinRule::Chord.matches(&board);
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].anchor, coord(1, 1));

        board
            .apply(coord(0, 0), CellAction::SetMark(CellMark::Flagged))
            .unwrap();
        assert_eq!(BuiltinRule::Chord.matches(&board).len(), 0);
    }

    #[test]
    fn test_standard_patterns_deduce_exact_mines_and_safes() {
        let rules = standard_patterns();
        assert_eq!(rules.len(), 4);

        // 1-2-1 pattern: mines at (1, 2) and (3, 2); reveal rows 0..=1 plus flanking (0, 2) and (4, 2)
        let mut board_121 = Board::from_mines(dims(5, 5), [coord(1, 2), coord(3, 2)]).unwrap();
        for y in 0..=1 {
            for x in 0..5 {
                board_121.apply(coord(x, y), CellAction::Reveal).unwrap();
            }
        }
        board_121.apply(coord(0, 2), CellAction::Reveal).unwrap();
        board_121.apply(coord(4, 2), CellAction::Reveal).unwrap();

        let applied_121 = rules[0].apply_once(&mut board_121);
        assert_eq!(applied_121, 3);
        assert_eq!(board_121.player_cell(coord(1, 2)).unwrap(), PlayerCell::Flagged);
        assert!(matches!(
            board_121.player_cell(coord(2, 2)).unwrap(),
            PlayerCell::Revealed { .. }
        ));
        assert_eq!(board_121.player_cell(coord(3, 2)).unwrap(), PlayerCell::Flagged);

        // Rotated vertical 1-2 pattern: mines at (2, 2) and (2, 3); reveal cols 0..=1 plus (2, 0)
        let mut board_12 = Board::from_mines(dims(5, 5), [coord(2, 2), coord(2, 3)]).unwrap();
        for y in 0..5 {
            for x in 0..=1 {
                board_12.apply(coord(x, y), CellAction::Reveal).unwrap();
            }
        }
        board_12.apply(coord(2, 0), CellAction::Reveal).unwrap();
        assert!(rules[2].match_count(&board_12) > 0);
        rules[2].apply_once(&mut board_12);
        assert_eq!(board_12.player_cell(coord(2, 3)).unwrap(), PlayerCell::Flagged);
    }

    #[test]
    fn test_simd_scan_matches_scalar_oracle_across_sizes_and_patterns() {
        fn cell_to_raw(cell: PlayerCell) -> u8 {
            match cell {
                PlayerCell::Revealed { adjacent_mines } => adjacent_mines.into_inner(),
                PlayerCell::OutOfBounds => 9,
                PlayerCell::Unrevealed => 10,
                PlayerCell::Question => 11,
                PlayerCell::Flagged => 12,
            }
        }

        fn scalar_scan(board: &Board, pat: &DynamicPattern) -> Vec<Coord> {
            let w = board.dimensions().width().into_inner();
            let h = board.dimensions().height().into_inner();
            let pw = pat.width().into_inner();
            let ph = pat.height().into_inner();
            let ax = i16::from(pat.anchor().x);
            let ay = i16::from(pat.anchor().y);
            let mut hits = Vec::new();

            for y in 0..h {
                for x in 0..w {
                    let mut ok = true;
                    for py in 0..ph {
                        for px in 0..pw {
                            let pred = pat.cell(px, py);
                            let bx = i16::from(x) + i16::from(px) - ax;
                            let by = i16::from(y) + i16::from(py) - ay;
                            let cell = if bx < 0 || by < 0 || bx >= i16::from(w) || by >= i16::from(h) {
                                PlayerCell::OutOfBounds
                            } else {
                                board
                                    .player_cell(coord(u8::try_from(bx).unwrap(), u8::try_from(by).unwrap()))
                                    .unwrap()
                            };
                            if !pred.matches_raw(cell_to_raw(cell)) {
                                ok = false;
                                break;
                            }
                        }
                        if !ok {
                            break;
                        }
                    }
                    if ok {
                        hits.push(coord(x, y));
                    }
                }
            }
            hits
        }

        for (w, h, mines) in [(5, 5, 4), (9, 9, 10), (30, 16, 60), (50, 50, 200)] {
            let mut board = Board::builder()
                .dimensions(dims(w, h))
                .mine_count(mines)
                .seed(77)
                .build();
            for (idx, (c, cell)) in board.true_cells().collect::<Vec<_>>().into_iter().enumerate() {
                if matches!(cell, TrueCell::Safe { .. }) && idx % 2 == 0 {
                    let _ = board.apply(c, CellAction::Reveal);
                } else if idx % 7 == 0 {
                    let _ = board.apply(c, CellAction::SetMark(CellMark::Flagged));
                } else if idx % 11 == 0 {
                    let _ = board.apply(c, CellAction::SetMark(CellMark::Question));
                }
            }

            let pat_strings = ["1.", "#R", "R*F\n*H*", "***\n*0*\n***", "W.F?C"];
            for s in pat_strings {
                let pat = DynamicPattern::from_str(s).unwrap();
                let compiled = CompiledPattern::compile(&pat);
                assert_eq!(compiled.scan(&board).collect::<Vec<_>>(), scalar_scan(&board, &pat));

                let end_col = pat.width().into_inner() - 1;
                let end_row = pat.height().into_inner() - 1;
                let shifted = pat.with_anchor(PatternAnchor::new(end_col, end_row)).unwrap();
                let compiled_shifted = CompiledPattern::compile(&shifted);
                assert_eq!(
                    compiled_shifted.scan(&board).collect::<Vec<_>>(),
                    scalar_scan(&board, &shifted),
                    "anchor mismatch on {w}x{h} for {s:?}"
                );
            }
        }
    }

    #[test]
    fn test_symmetric_predicates_with_asymmetric_target_rotates_all_directions() {
        let pat = DynamicPattern::from_str("..").unwrap();
        let mut targets = [[None; 7]; 7];
        targets[0][0] = Some(RuleAction::Flag);
        let rule = PatternRule::new("asymmetric-target", pat, targets).unwrap();

        let mut board = Board::builder().dimensions(dims(5, 5)).mine_count(0).seed(1).build();
        for y in 0..5 {
            for x in 0..5 {
                if !(x == 0 && (y == 0 || y == 1)) {
                    board.apply(coord(x, y), CellAction::Reveal).unwrap();
                }
            }
        }
        assert_ne!(rule.matches(&board).len(), 0);
        assert_ne!(rule.match_count(&board), 0);
        let _ = MineCount::try_new(0).unwrap();
    }

    #[test]
    fn test_user_pattern_rule_rotates_implicitly_and_flags() {
        let pat = DynamicPattern::from_str("1.").unwrap();
        let mut targets = [[None; 7]; 7];
        targets[0][1] = Some(RuleAction::Flag);
        let rule = PatternRule::new("flag-next-to-1", pat, targets).unwrap();

        let mut board = Board::builder().dimensions(dims(5, 5)).mine_count(1).seed(11).build();
        board.apply(coord(0, 0), CellAction::Reveal).unwrap();
        let one_coord = board
            .true_cells()
            .find_map(|(c, cell)| {
                matches!(cell, TrueCell::Safe { adjacent_mines } if adjacent_mines.into_inner() == 1).then_some(c)
            })
            .unwrap();
        board.apply(one_coord, CellAction::Reveal).unwrap();

        let applied = rule.apply_once(&mut board);
        assert!(applied >= 1);
        assert!(board.player_cells().any(|(_, cell)| cell == PlayerCell::Flagged));
    }

    #[test]
    fn test_flag_clear_mines_two_blanks_no_flags_and_chord_and_flood() {
        // Revealed 2 at (1, 1) with mines at (0, 0) and (1, 0), 0 flags placed, and all other 6 neighbors revealed
        let mut board = Board::from_mines(dims(5, 5), [coord(0, 0), coord(1, 0)]).unwrap();
        for c in [
            coord(2, 0),
            coord(0, 1),
            coord(1, 1),
            coord(2, 1),
            coord(0, 2),
            coord(1, 2),
            coord(2, 2),
        ] {
            board.apply(c, CellAction::Reveal).unwrap();
        }
        let matches = BuiltinRule::FlagClearMines.matches(&board);
        assert!(matches.iter().any(|rule_match| rule_match.anchor == coord(1, 1)));
        assert_eq!(BuiltinRule::FlagClearMines.apply_once(&mut board), 2);
        assert_eq!(board.player_cell(coord(0, 0)).unwrap(), PlayerCell::Flagged);
        assert_eq!(board.player_cell(coord(1, 0)).unwrap(), PlayerCell::Flagged);
        assert_eq!(BuiltinRule::FlagClearMines.match_count(&board), 0);

        // Chording: 2 at (1, 1) with 2 mines flagged at (1, 0) and (2, 0) reveals remaining blank neighbors
        let mut chord_board = Board::from_mines(dims(5, 5), [coord(1, 0), coord(2, 0)]).unwrap();
        chord_board.apply(coord(1, 1), CellAction::Reveal).unwrap();
        chord_board
            .apply(coord(1, 0), CellAction::SetMark(CellMark::Flagged))
            .unwrap();
        chord_board
            .apply(coord(2, 0), CellAction::SetMark(CellMark::Flagged))
            .unwrap();
        assert_eq!(BuiltinRule::Chord.match_count(&chord_board), 1);
        assert_eq!(BuiltinRule::Chord.apply_once(&mut chord_board), 6);
        assert!(matches!(
            chord_board.player_cell(coord(0, 0)).unwrap(),
            PlayerCell::Revealed { .. }
        ));
        assert!(matches!(
            chord_board.player_cell(coord(2, 1)).unwrap(),
            PlayerCell::Revealed { .. }
        ));

        // FloodFill: revealed 0 at (0, 0) reveals all 3 adjacent blank cells in one pass
        let mut flood_board = Board::from_mines(dims(5, 5), [coord(4, 4)]).unwrap();
        flood_board.apply(coord(0, 0), CellAction::Reveal).unwrap();
        assert_eq!(BuiltinRule::FloodFill.match_count(&flood_board), 1);
        assert_eq!(BuiltinRule::FloodFill.apply_once(&mut flood_board), 3);
    }

    #[test]
    fn test_builtin_single_pass_match_counts_matches_individual_counts() {
        let mut board = Board::builder()
            .dimensions(dims(12, 10))
            .mine_count(20)
            .seed(31)
            .build();
        for (idx, (c, cell)) in board.true_cells().collect::<Vec<_>>().into_iter().enumerate() {
            if matches!(cell, TrueCell::Safe { .. }) && idx % 3 != 0 {
                let _ = board.apply(c, CellAction::Reveal);
            } else if idx % 5 == 0 {
                let _ = board.apply(c, CellAction::SetMark(CellMark::Flagged));
            }
        }

        let combined = BuiltinRule::match_counts(&board);
        assert_eq!(combined.flood_fill, BuiltinRule::FloodFill.match_count(&board));
        assert_eq!(combined.chord, BuiltinRule::Chord.match_count(&board));
        assert_eq!(
            combined.flag_clear_mines,
            BuiltinRule::FlagClearMines.match_count(&board)
        );
    }

    #[test]
    fn test_preview_matches_canonicalization_and_unsat_compile() {
        let mut board = Board::from_mines(dims(5, 5), [coord(4, 4)]).unwrap();
        board.apply(coord(3, 3), CellAction::Reveal).unwrap();

        let pat = DynamicPattern::from_str("1.").unwrap();
        let rule_no_actions = PatternRule::new("preview-only", pat, [[None; 7]; 7]).unwrap();
        assert_eq!(rule_no_actions.match_count(&board), 0);
        assert_eq!(rule_no_actions.matches(&board).len(), 0);
        assert_eq!(rule_no_actions.apply_once(&mut board), 0);
        assert_ne!(rule_no_actions.preview_matches(&board).len(), 0);

        // Out-of-bounds padding cells and targets are canonicalized for PartialEq
        let mut dirty_cells = [[CellPredicate::ANY; 7]; 7];
        dirty_cells[0][0] = CellPredicate::revealed(MineCount::try_new(1).unwrap());
        dirty_cells[0][1] = CellPredicate::UNREVEALED;
        dirty_cells[6][6] = CellPredicate::FLAGGED;
        let clean_pat = DynamicPattern::from_str("1.").unwrap();
        let dirty_pat = DynamicPattern::new(
            PatternDim::try_new(2).unwrap(),
            PatternDim::try_new(1).unwrap(),
            PatternAnchor::new(0, 0),
            dirty_cells,
        )
        .unwrap();
        assert_eq!(clean_pat, dirty_pat);

        let mut dirty_targets = [[None; 7]; 7];
        dirty_targets[0][1] = Some(RuleAction::Flag);
        dirty_targets[5][5] = Some(RuleAction::Reveal);
        let mut clean_targets = [[None; 7]; 7];
        clean_targets[0][1] = Some(RuleAction::Flag);
        assert_eq!(
            PatternRule::new("r", clean_pat, clean_targets).unwrap(),
            PatternRule::new("r", dirty_pat, dirty_targets).unwrap()
        );

        // CellPredicate::NONE produces UNSATISFIABLE cleanly across full 7x7 grids
        let unsat_cells = [[CellPredicate::NONE; 7]; 7];
        let unsat_pat = DynamicPattern::new(
            PatternDim::try_new(7).unwrap(),
            PatternDim::try_new(7).unwrap(),
            PatternAnchor::new(0, 0),
            unsat_cells,
        )
        .unwrap();
        let compiled_unsat = CompiledPattern::compile(&unsat_pat);
        assert!(!compiled_unsat.is_satisfiable());
        assert_eq!(compiled_unsat.count_matches(&board), 0);
    }
}
