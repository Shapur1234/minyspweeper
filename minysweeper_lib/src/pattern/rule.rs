//! Pattern-driven action rules and built-in flood-fill / chording rules

use std::{collections::BTreeSet, str::FromStr, sync::OnceLock};

use crate::{
    board::{Board, CellAction, CellMark, Coord, CoordX, CoordY, MineCount, PlayerCell},
    pattern::{
        compiled::{CompiledPattern, DynamicPatternSet},
        error::PatternError,
        pattern::{DynamicPattern, PatternAnchor, transform_coord},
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

/// User-defined `1..=7 × 1..=7` pattern rule with implicit `D_4` rotation/reflection
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PatternRule {
    name: String,
    pattern: DynamicPattern,
    targets: [[Option<RuleAction>; 7]; 7],
    compiled_symmetries: DynamicPatternSet,
    symmetry_footprints: Vec<Vec<(i8, i8, Option<RuleAction>)>>,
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
        targets: [[Option<RuleAction>; 7]; 7],
    ) -> Result<Self, PatternError> {
        let w = usize::from(pattern.width().into_inner());
        let h = usize::from(pattern.height().into_inner());
        let ax = usize::from(pattern.anchor().x);
        let ay = usize::from(pattern.anchor().y);

        let mut compiled_symmetries = DynamicPatternSet::new();
        let mut symmetry_footprints = Vec::new();
        let mut seen = Vec::new();

        for t in 0u8..8 {
            let mut grid = [[CellPredicate::ANY; 7]; 7];
            let (tw, th) = if t < 4 { (w, h) } else { (h, w) };
            let (nax, nay) = transform_coord(ax, ay, w, h, t);
            let mut footprint = Vec::new();

            for (y, target_row) in targets.iter().enumerate().take(h) {
                for (x, &action) in target_row.iter().enumerate().take(w) {
                    let (nx, ny) = transform_coord(x, y, w, h, t);
                    let pred = pattern.cell(u8::try_from(x).expect("x < 7"), u8::try_from(y).expect("y < 7"));
                    grid[ny][nx] = pred;
                    if pred.bits() != CellPredicate::ANY.bits() || action.is_some() {
                        let dx = i8::try_from(nx).expect("nx < 7") - i8::try_from(nax).expect("nax < 7");
                        let dy = i8::try_from(ny).expect("ny < 7") - i8::try_from(nay).expect("nay < 7");
                        footprint.push((dx, dy, action));
                    }
                }
            }
            footprint.sort_unstable();

            let candidate = DynamicPattern::new(
                crate::pattern::PatternDim::try_new(u8::try_from(tw).expect("1..=7")).expect("1..=7"),
                crate::pattern::PatternDim::try_new(u8::try_from(th).expect("1..=7")).expect("1..=7"),
                PatternAnchor::new(u8::try_from(nax).expect("nax < 7"), u8::try_from(nay).expect("nay < 7")),
                grid,
            )?;

            let key = (candidate, footprint.clone());
            if !seen.contains(&key) {
                seen.push(key);
                compiled_symmetries.push(CompiledPattern::try_compile(&candidate)?);
                symmetry_footprints.push(footprint);
            }
        }

        Ok(Self {
            name: name.into(),
            pattern,
            targets,
            compiled_symmetries,
            symmetry_footprints,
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

    /// Finds all matches (across all `D_4` symmetries) and their pending cell actions on `board`
    #[must_use]
    pub fn matches(&self, board: &Board) -> Vec<RuleMatch> {
        let width = i16::from(board.dimensions().width().into_inner());
        let height = i16::from(board.dimensions().height().into_inner());
        let mut results = Vec::new();

        for hit in self.compiled_symmetries.scan(board) {
            let footprint = &self.symmetry_footprints[hit.pattern_index];
            let mut matched_cells = Vec::new();
            let mut actions = Vec::new();

            for &(dx, dy, rule_action) in footprint {
                let nx = i16::from(hit.coord.x().into_inner()) + i16::from(dx);
                let ny = i16::from(hit.coord.y().into_inner()) + i16::from(dy);
                if nx < 0 || ny < 0 || nx >= width || ny >= height {
                    continue;
                }
                let Some(cx) = u8::try_from(nx).ok().and_then(|v| CoordX::try_new(v).ok()) else {
                    continue;
                };
                let Some(cy) = u8::try_from(ny).ok().and_then(|v| CoordY::try_new(v).ok()) else {
                    continue;
                };
                let target_coord = Coord::builder().x(cx).y(cy).build();
                matched_cells.push(target_coord);

                if let Some(action) = rule_action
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

    /// Applies one pass of all matching rule actions to `board`, returning the number of actions applied
    pub fn apply_once(&self, board: &mut Board) -> usize {
        let pending: Vec<(Coord, CellAction)> = self.matches(board).into_iter().flat_map(|m| m.actions).collect();

        apply_unique_actions(board, &pending)
    }
}

/// Built-in pattern rules for flood-filling, chording, and flagging clear mines
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum BuiltinRule {
    /// `1×1` rule matching revealed `0` cells and revealing all clickable neighbors
    FloodFill,
    /// `3×3` rules matching revealed `1..=7` cells whose adjacent flag count matches the clue
    Chord,
    /// `3×3` rules matching revealed `1..=8` cells whose total hidden neighbors equal the clue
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

const NEIGHBOR_OFFSETS: [(i8, i8); 8] = [(-1, -1), (0, -1), (1, -1), (-1, 0), (1, 0), (-1, 1), (0, 1), (1, 1)];

/// Returns all `3×3` SIMD chording patterns across `1..=7` adjacent mines
#[must_use]
pub fn chording_patterns() -> &'static DynamicPatternSet {
    static SET: OnceLock<DynamicPatternSet> = OnceLock::new();
    SET.get_or_init(build_chording_pattern_set)
}

fn build_chording_pattern_set() -> DynamicPatternSet {
    let mut set = DynamicPatternSet::new();
    let not_flagged = CellPredicate::FLAGGED.complement();

    for mine_count in 1u8..=7 {
        let center_pred = CellPredicate::revealed(MineCount::from_bits(mine_count));
        for mask in 1u16..256 {
            if mask.count_ones() != u32::from(mine_count) {
                continue;
            }
            let mut cells = [[CellPredicate::ANY; 7]; 7];
            cells[1][1] = center_pred;
            for (bit, &(dx, dy)) in NEIGHBOR_OFFSETS.iter().enumerate() {
                let gx = usize::try_from(1 + dx).expect("0..=2");
                let gy = usize::try_from(1 + dy).expect("0..=2");
                cells[gy][gx] = if ((mask >> bit) & 1) != 0 {
                    CellPredicate::FLAGGED
                } else {
                    not_flagged
                };
            }
            let pat = DynamicPattern::new(
                crate::pattern::PatternDim::try_new(3).expect("3 in 1..=7"),
                crate::pattern::PatternDim::try_new(3).expect("3 in 1..=7"),
                PatternAnchor::new(1, 1),
                cells,
            )
            .expect("3x3 with anchor (1, 1) is valid");
            set.push(CompiledPattern::try_compile(&pat).expect("9 terms <= 49"));
        }
    }

    set
}

/// Returns all `3×3` SIMD clear-mine flagging patterns across `1..=8` adjacent mines
#[must_use]
pub fn flag_clear_mines_patterns() -> &'static DynamicPatternSet {
    static SET: OnceLock<DynamicPatternSet> = OnceLock::new();
    SET.get_or_init(build_flag_clear_mines_pattern_set)
}

fn build_flag_clear_mines_pattern_set() -> DynamicPatternSet {
    let mut set = DynamicPatternSet::new();

    for mine_count in 1u8..=8 {
        let center_pred = CellPredicate::revealed(MineCount::from_bits(mine_count));
        for mask in 1u16..256 {
            if mask.count_ones() != u32::from(mine_count) {
                continue;
            }
            let mut cells = [[CellPredicate::ANY; 7]; 7];
            cells[1][1] = center_pred;
            for (bit, &(dx, dy)) in NEIGHBOR_OFFSETS.iter().enumerate() {
                let gx = usize::try_from(1 + dx).expect("0..=2");
                let gy = usize::try_from(1 + dy).expect("0..=2");
                cells[gy][gx] = if ((mask >> bit) & 1) != 0 {
                    CellPredicate::ANY_HIDDEN
                } else {
                    CellPredicate::WALL_OR_REVEALED
                };
            }
            let pat = DynamicPattern::new(
                crate::pattern::PatternDim::try_new(3).expect("3 in 1..=7"),
                crate::pattern::PatternDim::try_new(3).expect("3 in 1..=7"),
                PatternAnchor::new(1, 1),
                cells,
            )
            .expect("3x3 with anchor (1, 1) is valid");
            set.push(CompiledPattern::try_compile(&pat).expect("9 terms <= 49"));
        }
    }

    set
}

impl BuiltinRule {
    /// Finds all matches and pending actions for this built-in rule on `board`
    #[must_use]
    pub fn matches(self, board: &Board) -> Vec<RuleMatch> {
        match self {
            Self::FloodFill => flood_fill_matches(board),
            Self::Chord => chord_matches(board),
            Self::FlagClearMines => flag_clear_mines_matches(board),
        }
    }

    /// Applies one pass of this built-in rule to `board`, returning the number of actions applied
    pub fn apply_once(self, board: &mut Board) -> usize {
        let pending: Vec<(Coord, CellAction)> = self.matches(board).into_iter().flat_map(|m| m.actions).collect();

        apply_unique_actions(board, &pending)
    }
}

const FLOOD_FILL_PATTERN: CompiledPattern = CompiledPattern::compile_raw(
    &{
        let mut g = [[CellPredicate::ANY; 7]; 7];
        g[0][0] = CellPredicate::revealed(MineCount::from_bits(0));
        g
    },
    1,
    1,
    PatternAnchor::new(0, 0),
);

fn flood_fill_matches(board: &Board) -> Vec<RuleMatch> {
    let mut out = Vec::new();
    for anchor in FLOOD_FILL_PATTERN.scan(board) {
        let actions: Vec<(Coord, CellAction)> = board
            .neighbors(anchor)
            .filter(|&c| matches!(board.player_cell(c), Ok(PlayerCell::Unrevealed | PlayerCell::Question)))
            .map(|c| (c, CellAction::Reveal))
            .collect();

        if !actions.is_empty() {
            let mut matched_cells = vec![anchor];
            matched_cells.extend(actions.iter().map(|&(c, _)| c));
            out.push(RuleMatch {
                anchor,
                matched_cells,
                actions,
            });
        }
    }
    out
}

fn chord_matches(board: &Board) -> Vec<RuleMatch> {
    let mut out = Vec::new();
    for hit in chording_patterns().scan(board) {
        let anchor = hit.coord;
        let mut flagged = Vec::new();
        let mut actions = Vec::new();
        for n in board.neighbors(anchor) {
            match board.player_cell(n) {
                Ok(PlayerCell::Flagged) => flagged.push(n),
                Ok(PlayerCell::Unrevealed | PlayerCell::Question) => actions.push((n, CellAction::Reveal)),
                _ => {}
            }
        }

        if !actions.is_empty() {
            let mut matched_cells = Vec::with_capacity(1 + flagged.len() + actions.len());
            matched_cells.push(anchor);
            matched_cells.extend(flagged);
            matched_cells.extend(actions.iter().map(|&(c, _)| c));
            out.push(RuleMatch {
                anchor,
                matched_cells,
                actions,
            });
        }
    }
    out
}

fn flag_clear_mines_matches(board: &Board) -> Vec<RuleMatch> {
    let mut out = Vec::new();
    for hit in flag_clear_mines_patterns().scan(board) {
        let anchor = hit.coord;
        let mut flagged = Vec::new();
        let mut actions = Vec::new();
        for n in board.neighbors(anchor) {
            match board.player_cell(n) {
                Ok(PlayerCell::Flagged) => flagged.push(n),
                Ok(PlayerCell::Unrevealed | PlayerCell::Question) => {
                    actions.push((n, CellAction::SetMark(CellMark::Flagged)));
                }
                _ => {}
            }
        }

        if !actions.is_empty() {
            let mut matched_cells = Vec::with_capacity(1 + flagged.len() + actions.len());
            matched_cells.push(anchor);
            matched_cells.extend(flagged);
            matched_cells.extend(actions.iter().map(|&(c, _)| c));
            out.push(RuleMatch {
                anchor,
                matched_cells,
                actions,
            });
        }
    }
    out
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

fn apply_unique_actions(board: &mut Board, actions: &[(Coord, CellAction)]) -> usize {
    let mut seen = BTreeSet::new();
    let mut applied = 0usize;
    for &(coord, action) in actions {
        if !seen.insert((coord, action)) {
            continue;
        }
        if matches!(
            board.apply(coord, action),
            Ok(crate::board::StepOutcome::Updated { .. })
        ) {
            applied += 1;
        }
    }
    applied
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        board::{BoardHeight, BoardWidth, Dimensions, GameStatus, TrueCell},
        pattern::{Pattern, PatternDim},
    };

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

        // 2x2 pattern anchored at (1, 1) requiring OutOfBounds '#' on left & top (matches top-left corner (0, 0))
        let corner_pat = Pattern::<2, 2>::from_ascii(["##", "#R"], PatternAnchor::new(1, 1)).unwrap();
        let compiled = CompiledPattern::compile(&corner_pat);
        let hits: Vec<_> = compiled.scan(&board).collect();
        assert_eq!(hits, vec![coord(0, 0)]);

        // Symmetry expansion of 2x1 pattern ("#R") matches all 4 edges where an OOB cell borders a revealed cell
        let edge_pat = Pattern::<2, 1>::from_ascii(["#R"], PatternAnchor::new(1, 0)).unwrap();
        let sym_set = edge_pat.symmetries();
        let sym_hits: Vec<_> = sym_set.scan(&board).collect();
        assert_ne!(sym_hits.len(), 0);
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

        // Reveal an adjacent '1' cell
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
    fn test_chording_patterns_count_and_exact_flag_matching() {
        // 2^8 - 2 = 254 non-empty proper subsets of 8 neighbors (1..=7 flags)
        assert_eq!(chording_patterns().len(), 254);

        let mut board = Board::builder().dimensions(dims(5, 5)).mine_count(1).seed(11).build();
        board.apply(coord(0, 0), CellAction::Reveal).unwrap();
        let mine = board
            .true_cells()
            .find_map(|(c, cell)| matches!(cell, TrueCell::Mine).then_some(c))
            .unwrap();
        let one_cell = board
            .true_cells()
            .find_map(|(c, cell)| {
                matches!(cell, TrueCell::Safe { adjacent_mines } if adjacent_mines.into_inner() == 1).then_some(c)
            })
            .unwrap();

        board.apply(one_cell, CellAction::Reveal).unwrap();
        // Unflagged mine: must NOT match any chording pattern
        assert_eq!(BuiltinRule::Chord.matches(&board).len(), 0);

        // Flagging the mine enables chording on one_cell
        board.apply(mine, CellAction::SetMark(CellMark::Flagged)).unwrap();
        let matches = BuiltinRule::Chord.matches(&board);
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].anchor, one_cell);
        assert!(!matches[0].actions.is_empty());

        // Overflagging (2 flags around a 1) must NOT match any chording pattern
        let extra = board.neighbors(one_cell).find(|&c| c != mine).unwrap();
        board.apply(extra, CellAction::SetMark(CellMark::Flagged)).unwrap();
        assert_eq!(BuiltinRule::Chord.matches(&board).len(), 0);
    }

    #[test]
    fn test_ring_of_ones_around_mine_chords_and_highlights_outer_neighbors() {
        // Find a 5x5 board where a revealed '1' borders a flagged center and has unrevealed outer neighbors
        let mut board = Board::builder().dimensions(dims(5, 5)).mine_count(1).seed(3).build();
        board.apply(coord(0, 0), CellAction::Reveal).unwrap();
        let mine = board
            .true_cells()
            .find_map(|(c, cell)| matches!(cell, TrueCell::Mine).then_some(c))
            .unwrap();

        for n in board.neighbors(mine).collect::<Vec<_>>() {
            board.apply(n, CellAction::Reveal).unwrap();
        }

        // Before flagging the center mine, no chord matches exist
        assert_eq!(BuiltinRule::Chord.matches(&board).len(), 0);

        // After flagging the center mine, every '1' neighbor with outer unrevealed cells highlights & chords them
        board.apply(mine, CellAction::SetMark(CellMark::Flagged)).unwrap();
        let chord_hits = BuiltinRule::Chord.matches(&board);
        assert_ne!(chord_hits.len(), 0);

        let revealed_count = BuiltinRule::Chord.apply_once(&mut board);
        assert!(revealed_count > 0);
        assert_eq!(BuiltinRule::Chord.matches(&board).len(), 0);
    }

    #[test]
    fn test_flag_clear_mines_patterns_on_ring_of_ones() {
        assert_eq!(flag_clear_mines_patterns().len(), 255);

        let mut board = Board::builder().dimensions(dims(5, 5)).mine_count(1).seed(3).build();
        board.apply(coord(0, 0), CellAction::Reveal).unwrap();
        let mine = board
            .true_cells()
            .find_map(|(c, cell)| matches!(cell, TrueCell::Mine).then_some(c))
            .unwrap();

        // Reveal safe cells except one distant cell so the game remains in Playing state
        let mut skipped_one = false;
        let mine_neighbors: Vec<_> = board.neighbors(mine).collect();
        for (c, cell) in board.true_cells().collect::<Vec<_>>() {
            if matches!(cell, TrueCell::Safe { .. }) {
                if !skipped_one && c != coord(0, 0) && !mine_neighbors.contains(&c) {
                    skipped_one = true;
                    continue;
                }
                let _ = board.apply(c, CellAction::Reveal);
            }
        }

        let matches = BuiltinRule::FlagClearMines.matches(&board);
        assert_ne!(matches.len(), 0);
        assert!(
            matches
                .iter()
                .all(|m| m.actions == vec![(mine, CellAction::SetMark(CellMark::Flagged))])
        );

        let flagged = BuiltinRule::FlagClearMines.apply_once(&mut board);
        assert_eq!(flagged, 1);
        assert_eq!(board.player_cell(mine).unwrap(), PlayerCell::Flagged);
        assert_eq!(BuiltinRule::FlagClearMines.matches(&board).len(), 0);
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
                let compiled: CompiledPattern = CompiledPattern::try_compile(&pat).unwrap();
                let simd_hits: Vec<_> = compiled.scan(&board).collect();
                let expected_hits = scalar_scan(&board, &pat);
                assert_eq!(simd_hits, expected_hits, "mismatch on {w}x{h} for pattern {s:?}");
            }
        }
    }

    #[test]
    fn test_symmetric_predicates_with_asymmetric_target_rotates_all_directions() {
        // Predicates are symmetric (".."), but target is only at (0, 0) -> Flag
        let pat = DynamicPattern::from_str("..").unwrap();
        let mut targets = [[None; 7]; 7];
        targets[0][0] = Some(RuleAction::Flag);
        let rule = PatternRule::new("asymmetric-target", pat, targets).unwrap();

        let mut board = Board::builder().dimensions(dims(5, 5)).mine_count(0).seed(1).build();
        // Reveal all except (0, 0) and (0, 1) (vertical pair)
        for y in 0..5 {
            for x in 0..5 {
                if !(x == 0 && (y == 0 || y == 1)) {
                    board.apply(coord(x, y), CellAction::Reveal).unwrap();
                }
            }
        }
        let matches = rule.matches(&board);
        assert_ne!(matches.len(), 0);
    }

    #[test]
    fn test_standard_patterns_construct_cleanly() {
        let rules = standard_patterns();
        assert_eq!(rules.len(), 4);
        assert_eq!(rules[0].name(), "1-2-1");
        assert_eq!(rules[1].name(), "1-2-2-1");
        assert_eq!(rules[2].name(), "1-2");
        assert_eq!(rules[3].name(), "1-1");
    }

    #[test]
    fn test_user_pattern_rule_rotates_implicitly_and_flags() {
        // 2x1 pattern: revealed '1' next to an unrevealed '.' -> flag the '.'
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
        let _ = PatternDim::try_new(1).unwrap();
    }
}
