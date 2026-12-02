//! Core minesweeper [`Board`]

#[cfg(feature = "pattern")]
use std::simd::Simd;

use rand::{RngExt, SeedableRng, rngs::SysRng};
use rand_chacha::ChaCha8Rng;

use crate::board::{
    cell::{
        GRID_DIM, HALO, MAX_PLAYABLE_CELLS, RawGrid, current_mark, is_clickable, is_flagged, is_mine, is_revealed,
        next_cycle_mark, player_cell, precompute_grid, reveal_safe, true_cell, with_mark,
    },
    error::{BoardError, BoundsError},
    state::{CellAction, CellMark, GameStatus, OpeningRule, PlayerCell, StepOutcome, TrueCell},
    types::{Coord, CoordX, CoordY, Dimensions},
};

/// Minesweeper board storing ground-truth and player state in a 4 KiB nibble grid
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Board {
    grid: RawGrid,
    dimensions: Dimensions,
    mine_count: u16,
    status: GameStatus,
    relocation_seed: u64,
    has_revealed: bool,
}

#[bon::bon]
impl Board {
    /// Generates a new [`Board`] with `ChaCha8Rng` mine placement, optional seed, and [`OpeningRule`]
    #[builder]
    #[must_use]
    pub fn new(
        #[builder(default)] dimensions: Dimensions,
        #[builder(default = 10)] mine_count: u16,
        seed: Option<u64>,
        #[builder(default)] opening: OpeningRule,
    ) -> Self {
        let total_cells = dimensions.cell_count();
        let actual_mines = mine_count.min(dimensions.max_mines());
        let mut rng = make_rng(seed);
        let grid = generate_grid(dimensions, actual_mines, &mut rng);
        let relocation_seed = rng.random();
        let status = GameStatus::Playing {
            remaining_safe_tiles: total_cells - actual_mines,
            flags_placed: 0,
        };

        Self {
            grid,
            dimensions,
            mine_count: actual_mines,
            status,
            relocation_seed,
            has_revealed: matches!(opening, OpeningRule::FixedLayout),
        }
    }
}

impl Board {
    /// Builds a deterministic [`Board`] from explicit mine coordinates with fixed layout
    ///
    /// # Errors
    ///
    /// Returns [`BoardError::Bounds`] if any coordinate is outside `dimensions`,
    /// [`BoardError::DuplicateMine`] if a coordinate appears more than once, or
    /// [`BoardError::NoSafeTiles`] if every cell contains a mine
    pub fn from_mines(dimensions: Dimensions, mines: impl IntoIterator<Item = Coord>) -> Result<Self, BoardError> {
        let width = usize::from(dimensions.width().into_inner());
        let height = usize::from(dimensions.height().into_inner());
        let mut mine_flat = [0u8; GRID_DIM * GRID_DIM];
        let mut mine_count = 0u16;

        for coord in mines {
            let (gx, gy) = backing_coords_for(dimensions, coord)?;
            let idx = (gy << 6) | gx;
            if mine_flat[idx] != 0 {
                return Err(BoardError::DuplicateMine { coord });
            }
            mine_flat[idx] = 1;
            mine_count += 1;
        }

        let total_cells = dimensions.cell_count();
        if mine_count >= total_cells {
            return Err(BoardError::NoSafeTiles { dimensions });
        }

        let grid = precompute_grid(&mine_flat, width, height);
        Ok(Self {
            grid,
            dimensions,
            mine_count,
            status: GameStatus::Playing {
                remaining_safe_tiles: total_cells - mine_count,
                flags_placed: 0,
            },
            relocation_seed: 0,
            has_revealed: true,
        })
    }

    /// Returns the playable board dimensions
    #[must_use]
    pub const fn dimensions(&self) -> Dimensions {
        self.dimensions
    }

    /// Returns the total number of mines on the board
    #[must_use]
    pub const fn mine_count(&self) -> u16 {
        self.mine_count
    }

    /// Returns the current [`GameStatus`]
    #[must_use]
    pub const fn status(&self) -> GameStatus {
        self.status
    }

    /// Returns `true` after the opening layout is locked by a reveal or fixed construction
    #[must_use]
    pub const fn has_revealed(&self) -> bool {
        self.has_revealed
    }

    /// Returns the player-visible cell state at `coord`
    ///
    /// # Errors
    ///
    /// Returns [`BoundsError::OutOfBounds`] if `coord` lies outside the playable board
    pub fn player_cell(&self, coord: Coord) -> Result<PlayerCell, BoundsError> {
        let (gx, gy) = backing_coords_for(self.dimensions, coord)?;
        Ok(player_cell(self.grid.0[gy][gx]))
    }

    /// Returns the ground-truth cell state at `coord`
    ///
    /// # Errors
    ///
    /// Returns [`BoundsError::OutOfBounds`] if `coord` lies outside the playable board
    pub fn true_cell(&self, coord: Coord) -> Result<TrueCell, BoundsError> {
        let (gx, gy) = backing_coords_for(self.dimensions, coord)?;
        Ok(true_cell(self.grid.0[gy][gx]))
    }

    /// Applies a [`CellAction`] to the cell at `coord`
    ///
    /// # Errors
    ///
    /// Returns [`BoundsError::OutOfBounds`] if `coord` lies outside the playable board
    pub fn apply(&mut self, coord: Coord, action: CellAction) -> Result<StepOutcome, BoundsError> {
        let (gx, gy) = backing_coords_for(self.dimensions, coord)?;
        let GameStatus::Playing {
            remaining_safe_tiles,
            mut flags_placed,
        } = self.status
        else {
            return Ok(StepOutcome::NoChange);
        };

        let outcome = match action {
            CellAction::Reveal => self.apply_reveal(coord, gx, gy, remaining_safe_tiles, flags_placed),
            CellAction::SetMark(mark) => {
                let slot = &mut self.grid.0[gy][gx];
                apply_mark(slot, mark, &mut flags_placed).map_or(StepOutcome::NoChange, |()| {
                    self.status = GameStatus::Playing {
                        remaining_safe_tiles,
                        flags_placed,
                    };
                    StepOutcome::Updated { status: self.status }
                })
            }
            CellAction::CycleMark => {
                let slot = &mut self.grid.0[gy][gx];
                let Some(next) = next_cycle_mark(*slot) else {
                    return Ok(StepOutcome::NoChange);
                };
                apply_mark(slot, next, &mut flags_placed).map_or(StepOutcome::NoChange, |()| {
                    self.status = GameStatus::Playing {
                        remaining_safe_tiles,
                        flags_placed,
                    };
                    StepOutcome::Updated { status: self.status }
                })
            }
        };

        Ok(outcome)
    }

    /// Reveals `start` (if clickable) and iteratively floods any connected `0`-mine regions
    ///
    /// # Errors
    ///
    /// Returns [`BoundsError::OutOfBounds`] if `start` lies outside the playable board
    pub fn flood_fill(&mut self, start: Coord) -> Result<usize, BoundsError> {
        let (start_col, start_row) = backing_coords_for(self.dimensions, start)?;
        if !matches!(self.status, GameStatus::Playing { .. }) {
            return Ok(0);
        }

        let mut revealed_count = 0usize;
        if is_clickable(self.grid.0[start_row][start_col])
            && matches!(self.apply(start, CellAction::Reveal)?, StepOutcome::Updated { .. })
        {
            revealed_count += 1;
        }

        let GameStatus::Playing {
            mut remaining_safe_tiles,
            flags_placed,
        } = self.status
        else {
            return Ok(revealed_count);
        };

        if (self.grid.0[start_row][start_col] & 0x0F) != 0 {
            return Ok(revealed_count);
        }

        let mut stack = [(0u8, 0u8); MAX_PLAYABLE_CELLS];
        let mut stack_len = 1usize;
        #[allow(clippy::cast_possible_truncation, reason = "backing coords <= 56 fit in u8")]
        {
            stack[0] = (start_col as u8, start_row as u8);
        }

        while stack_len > 0 && remaining_safe_tiles > 0 {
            stack_len -= 1;
            let (col_u8, row_u8) = stack[stack_len];
            let col = usize::from(col_u8);
            let row = usize::from(row_u8);

            for ny in (row - 1)..=(row + 1) {
                for nx in (col - 1)..=(col + 1) {
                    if nx == col && ny == row {
                        continue;
                    }
                    let byte = self.grid.0[ny][nx];
                    if !is_clickable(byte) {
                        continue;
                    }
                    let revealed = reveal_safe(byte);
                    self.grid.0[ny][nx] = revealed;
                    revealed_count += 1;
                    remaining_safe_tiles -= 1;
                    if revealed.trailing_zeros() >= 4 {
                        #[allow(clippy::cast_possible_truncation, reason = "backing neighbor coords <= 57 fit in u8")]
                        {
                            stack[stack_len] = (nx as u8, ny as u8);
                        }
                        stack_len += 1;
                    }
                    if remaining_safe_tiles == 0 {
                        self.status = GameStatus::Won;
                        return Ok(revealed_count);
                    }
                }
            }
        }

        self.status = if remaining_safe_tiles == 0 {
            GameStatus::Won
        } else {
            GameStatus::Playing {
                remaining_safe_tiles,
                flags_placed,
            }
        };

        Ok(revealed_count)
    }

    /// Reveals all clickable neighbors around a satisfied revealed cell, returning revealed count
    ///
    /// # Errors
    ///
    /// Returns [`BoundsError::OutOfBounds`] if `coord` lies outside the playable board
    pub fn chord(&mut self, coord: Coord) -> Result<usize, BoundsError> {
        let Some(summary) = self.chord_summary(coord)? else {
            return Ok(0);
        };
        if summary.flagged_neighbors != summary.clue || summary.clickable_len == 0 {
            return Ok(0);
        }

        let mut revealed_count = 0usize;
        for &target in &summary.clickable[..summary.clickable_len] {
            if !matches!(self.status, GameStatus::Playing { .. }) {
                break;
            }
            if matches!(self.apply(target, CellAction::Reveal)?, StepOutcome::Updated { .. }) {
                revealed_count += 1;
            }
        }
        Ok(revealed_count)
    }

    /// Flags all clickable neighbors around a revealed clue whose remaining hidden neighbors equal its clue
    ///
    /// # Errors
    ///
    /// Returns [`BoundsError::OutOfBounds`] if `coord` lies outside the playable board
    pub fn flag_chord(&mut self, coord: Coord) -> Result<usize, BoundsError> {
        let Some(summary) = self.chord_summary(coord)? else {
            return Ok(0);
        };
        let remaining_hidden = summary.clickable_len;
        if remaining_hidden == 0
            || usize::from(summary.flagged_neighbors) + remaining_hidden != usize::from(summary.clue)
        {
            return Ok(0);
        }

        let mut flagged_count = 0usize;
        for &target in &summary.clickable[..remaining_hidden] {
            if matches!(
                self.apply(target, CellAction::SetMark(CellMark::Flagged))?,
                StepOutcome::Updated { .. }
            ) {
                flagged_count += 1;
            }
        }
        Ok(flagged_count)
    }

    fn chord_summary(&self, coord: Coord) -> Result<Option<ChordSummary>, BoundsError> {
        let (gx, gy) = backing_coords_for(self.dimensions, coord)?;
        if !matches!(self.status, GameStatus::Playing { .. }) {
            return Ok(None);
        }
        let PlayerCell::Revealed { adjacent_mines } = player_cell(self.grid.0[gy][gx]) else {
            return Ok(None);
        };
        let clue = adjacent_mines.into_inner();
        if clue == 0 {
            return Ok(None);
        }

        let mut flagged_neighbors = 0u8;
        let mut clickable = [Coord::default(); 8];
        let mut clickable_len = 0usize;

        for neighbor in neighbor_coords(self.dimensions, coord) {
            let ngx = usize::from(neighbor.x().into_inner()) + HALO;
            let ngy = usize::from(neighbor.y().into_inner()) + HALO;
            let byte = self.grid.0[ngy][ngx];
            if is_flagged(byte) {
                flagged_neighbors += 1;
            } else if is_clickable(byte) {
                clickable[clickable_len] = neighbor;
                clickable_len += 1;
            }
        }

        Ok(Some(ChordSummary {
            clue,
            flagged_neighbors,
            clickable,
            clickable_len,
        }))
    }

    /// Copies player marks from `source` onto matching unrevealed tiles when dimensions match
    pub fn copy_marks_from(&mut self, source: &Self) {
        if self.dimensions != source.dimensions {
            return;
        }
        let width = usize::from(self.dimensions.width().into_inner());
        let height = usize::from(self.dimensions.height().into_inner());
        let flags_placed = self.grid.copy_marks_from(&source.grid, width, height);
        if let GameStatus::Playing {
            remaining_safe_tiles, ..
        } = self.status
        {
            self.status = GameStatus::Playing {
                remaining_safe_tiles,
                flags_placed,
            };
        }
    }

    /// Iterates over all playable coordinates and their player-visible cell states
    pub fn player_cells(&self) -> impl Iterator<Item = (Coord, PlayerCell)> + '_ {
        let width = self.dimensions.width().into_inner();
        let height = self.dimensions.height().into_inner();
        gen move {
            for y in 0..height {
                let Ok(cy) = CoordY::try_new(y) else {
                    continue;
                };
                let row = &self.grid.0[usize::from(y) + HALO];
                for x in 0..width {
                    let Ok(cx) = CoordX::try_new(x) else {
                        continue;
                    };
                    let coord = Coord::builder().x(cx).y(cy).build();
                    yield (coord, player_cell(row[usize::from(x) + HALO]));
                }
            }
        }
    }

    /// Iterates over all playable coordinates and their ground-truth cell states
    pub fn true_cells(&self) -> impl Iterator<Item = (Coord, TrueCell)> + '_ {
        let width = self.dimensions.width().into_inner();
        let height = self.dimensions.height().into_inner();
        gen move {
            for y in 0..height {
                let Ok(cy) = CoordY::try_new(y) else {
                    continue;
                };
                let row = &self.grid.0[usize::from(y) + HALO];
                for x in 0..width {
                    let Ok(cx) = CoordX::try_new(x) else {
                        continue;
                    };
                    let coord = Coord::builder().x(cx).y(cy).build();
                    yield (coord, true_cell(row[usize::from(x) + HALO]));
                }
            }
        }
    }

    /// Iterates over all in-bounds 8-connected neighbors of `coord`
    pub fn neighbors(&self, coord: Coord) -> impl Iterator<Item = Coord> + use<> {
        neighbor_coords(self.dimensions, coord)
    }

    #[cfg(feature = "pattern")]
    #[must_use]
    pub(crate) fn sanitized_row(&self, backing_row: usize) -> Simd<u8, 64> {
        self.grid.sanitized_row(backing_row)
    }

    #[cfg(feature = "solver")]
    #[inline]
    #[must_use]
    pub(crate) const fn raw_player_byte(&self, x: u8, y: u8) -> u8 {
        self.grid.raw_player_nibble(x, y)
    }

    fn apply_reveal(
        &mut self,
        coord: Coord,
        gx: usize,
        gy: usize,
        remaining_safe_tiles: u16,
        flags_placed: u16,
    ) -> StepOutcome {
        let byte = self.grid.0[gy][gx];
        if !is_clickable(byte) {
            return StepOutcome::NoChange;
        }

        if !self.has_revealed {
            self.has_revealed = true;
            if remaining_safe_tiles > 0 {
                self.ensure_safe_opening(coord);
            }
        }

        let slot = &mut self.grid.0[gy][gx];
        if is_mine(*slot) {
            self.status = GameStatus::Lost { exploded_at: coord };
            return StepOutcome::Updated { status: self.status };
        }

        *slot = reveal_safe(*slot);

        let remaining_safe_tiles = remaining_safe_tiles - 1;
        self.status = if remaining_safe_tiles == 0 {
            GameStatus::Won
        } else {
            GameStatus::Playing {
                remaining_safe_tiles,
                flags_placed,
            }
        };

        StepOutcome::Updated { status: self.status }
    }

    fn ensure_safe_opening(&mut self, first_click: Coord) {
        let width = usize::from(self.dimensions.width().into_inner());
        let height = usize::from(self.dimensions.height().into_inner());
        let total_cells = self.dimensions.cell_count();
        let first_x = usize::from(first_click.x().into_inner());
        let first_y = usize::from(first_click.y().into_inner());

        let zone_width = usize::from(first_x > 0) + 1 + usize::from(first_x + 1 < width);
        let zone_height = usize::from(first_y > 0) + 1 + usize::from(first_y + 1 < height);
        let safe_zone_cells = u16::try_from(zone_width * zone_height).expect("3x3 zone <= 9");
        let protect_neighbors = total_cells.saturating_sub(safe_zone_cells) >= self.mine_count;

        let mut mine_flat = [0u8; GRID_DIM * GRID_DIM];
        let mut mines_to_move = 0usize;
        let mut free_slots = [0u16; MAX_PLAYABLE_CELLS];
        let mut free_len = 0usize;

        for (dy, row) in self.grid.0[HALO..HALO + height].iter().enumerate() {
            let row_idx = HALO + dy;
            for (dx, &byte) in row[HALO..HALO + width].iter().enumerate() {
                let col_idx = HALO + dx;
                let in_protected = if protect_neighbors {
                    dx.abs_diff(first_x) <= 1 && dy.abs_diff(first_y) <= 1
                } else {
                    dx == first_x && dy == first_y
                };
                if is_mine(byte) {
                    if in_protected {
                        mines_to_move += 1;
                    } else {
                        mine_flat[(row_idx << 6) | col_idx] = 1;
                    }
                } else if !in_protected {
                    free_slots[free_len] = u16::try_from(dy * width + dx).expect("MAX_PLAYABLE_CELLS fits in u16");
                    free_len += 1;
                }
            }
        }

        if mines_to_move == 0 {
            return;
        }

        let mut rng = ChaCha8Rng::seed_from_u64(self.relocation_seed);
        self.relocation_seed = rng.random();
        for i in 0..mines_to_move {
            let swap_idx = rng.random_range(i..free_len);
            free_slots.swap(i, swap_idx);
            let cell_idx = usize::from(free_slots[i]);
            let x = cell_idx % width;
            let y = cell_idx / width;
            mine_flat[((y + HALO) << 6) | (x + HALO)] = 1;
        }

        let mut new_grid = precompute_grid(&mine_flat, width, height);
        new_grid.copy_marks_from(&self.grid, width, height);
        self.grid = new_grid;
    }
}

fn neighbor_coords(dimensions: Dimensions, coord: Coord) -> impl Iterator<Item = Coord> {
    let width = i16::from(dimensions.width().into_inner());
    let height = i16::from(dimensions.height().into_inner());
    let x0 = i16::from(coord.x().into_inner());
    let y0 = i16::from(coord.y().into_inner());

    gen move {
        for dy in -1i16..=1 {
            for dx in -1i16..=1 {
                if dx == 0 && dy == 0 {
                    continue;
                }
                let nx = x0 + dx;
                let ny = y0 + dy;
                if nx >= 0
                    && ny >= 0
                    && nx < width
                    && ny < height
                    && let (Some(cx), Some(cy)) = (
                        u8::try_from(nx).ok().and_then(|v| CoordX::try_new(v).ok()),
                        u8::try_from(ny).ok().and_then(|v| CoordY::try_new(v).ok()),
                    )
                {
                    yield Coord::builder().x(cx).y(cy).build();
                }
            }
        }
    }
}

fn backing_coords_for(dimensions: Dimensions, coord: Coord) -> Result<(usize, usize), BoundsError> {
    if dimensions.contains(coord) {
        Ok((
            usize::from(coord.x().into_inner()) + HALO,
            usize::from(coord.y().into_inner()) + HALO,
        ))
    } else {
        Err(BoundsError::OutOfBounds { coord, dimensions })
    }
}

fn make_rng(seed: Option<u64>) -> ChaCha8Rng {
    match seed {
        Some(seed) => ChaCha8Rng::seed_from_u64(seed),
        None => ChaCha8Rng::try_from_rng(&mut SysRng).expect("OS RNG should be available"),
    }
}

fn generate_grid(dimensions: Dimensions, mine_count: u16, rng: &mut ChaCha8Rng) -> RawGrid {
    let width = usize::from(dimensions.width().into_inner());
    let height = usize::from(dimensions.height().into_inner());
    let mut pool = [0u16; MAX_PLAYABLE_CELLS];
    let pool_len = width * height;

    for (idx, slot) in pool[..pool_len].iter_mut().enumerate() {
        *slot = u16::try_from(idx).expect("MAX_PLAYABLE_CELLS fits in u16");
    }

    let mut mine_flat = [0u8; GRID_DIM * GRID_DIM];
    let mines_to_place = usize::from(mine_count).min(pool_len);
    for i in 0..mines_to_place {
        let swap_idx = rng.random_range(i..pool_len);
        pool.swap(i, swap_idx);
        let cell_idx = usize::from(pool[i]);
        let x = cell_idx % width;
        let y = cell_idx / width;
        mine_flat[((y + HALO) << 6) | (x + HALO)] = 1;
    }

    precompute_grid(&mine_flat, width, height)
}

struct ChordSummary {
    clue: u8,
    flagged_neighbors: u8,
    clickable: [Coord; 8],
    clickable_len: usize,
}

fn apply_mark(slot: &mut u8, target: CellMark, flags_placed: &mut u16) -> Option<()> {
    if is_revealed(*slot) {
        return None;
    }
    let current = current_mark(*slot)?;
    if current == target {
        return None;
    }

    if current == CellMark::Flagged {
        *flags_placed -= 1;
    }
    if target == CellMark::Flagged {
        *flags_placed += 1;
    }

    *slot = with_mark(*slot, target);
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::types::{BoardHeight, BoardWidth, MineCount};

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
    fn test_seed_determinism_and_uniqueness() {
        let board_a = Board::builder().seed(42).build();
        let board_b = Board::builder().seed(42).build();
        let board_c = Board::builder().seed(99).build();

        let truth_a: Vec<_> = board_a.true_cells().collect();
        let truth_b: Vec<_> = board_b.true_cells().collect();
        let truth_c: Vec<_> = board_c.true_cells().collect();

        assert_eq!(truth_a, truth_b);
        assert_ne!(truth_a, truth_c);
        assert_eq!(truth_a.len(), 81);
        assert_eq!(
            truth_a
                .iter()
                .filter(|(_, cell)| matches!(cell, TrueCell::Mine))
                .count(),
            10
        );
    }

    #[test]
    fn test_simd_adjacency_matches_scalar_oracle() {
        let sizes = [(5, 5, 6), (9, 9, 10), (16, 16, 40), (30, 16, 99), (50, 50, 500)];

        for (w, h, mines) in sizes {
            let board = Board::builder()
                .dimensions(dims(w, h))
                .mine_count(mines)
                .seed(123)
                .build();

            for y in 0..h {
                for x in 0..w {
                    let c = coord(x, y);
                    let cell = board.true_cell(c).unwrap();
                    if matches!(cell, TrueCell::Mine) {
                        continue;
                    }

                    let mut expected_adj = 0u8;
                    for dy in -1i16..=1 {
                        for dx in -1i16..=1 {
                            if dx == 0 && dy == 0 {
                                continue;
                            }
                            let nx = i16::from(x) + dx;
                            let ny = i16::from(y) + dy;
                            if nx >= 0
                                && ny >= 0
                                && nx < i16::from(w)
                                && ny < i16::from(h)
                                && matches!(
                                    board
                                        .true_cell(coord(u8::try_from(nx).unwrap(), u8::try_from(ny).unwrap()))
                                        .unwrap(),
                                    TrueCell::Mine
                                )
                            {
                                expected_adj += 1;
                            }
                        }
                    }

                    assert_eq!(
                        cell,
                        TrueCell::Safe {
                            adjacent_mines: MineCount::try_new(expected_adj).unwrap()
                        },
                        "mismatch at ({x}, {y}) on {w}x{h}"
                    );
                }
            }
        }
    }

    #[test]
    fn test_max_mine_field_guarantees_safe_first_click_and_zero_mine_field() {
        let mut full = Board::builder().dimensions(dims(5, 5)).mine_count(25).seed(7).build();
        assert_eq!(
            full.status(),
            GameStatus::Playing {
                remaining_safe_tiles: 1,
                flags_placed: 0
            }
        );
        assert_eq!(
            full.apply(coord(0, 0), CellAction::Reveal).unwrap(),
            StepOutcome::Updated {
                status: GameStatus::Won
            }
        );

        let empty = Board::builder().dimensions(dims(5, 5)).mine_count(0).seed(7).build();
        assert_eq!(
            empty.status(),
            GameStatus::Playing {
                remaining_safe_tiles: 25,
                flags_placed: 0
            }
        );
        assert!(empty.true_cells().all(|(_, cell)| {
            cell == TrueCell::Safe {
                adjacent_mines: MineCount::default(),
            }
        }));
    }

    #[test]
    fn test_out_of_bounds_errors() {
        let mut board = Board::builder().dimensions(dims(5, 5)).mine_count(3).seed(1).build();
        let oob_x = coord(5, 0);
        let oob_y = coord(0, 5);

        assert_eq!(
            board.player_cell(oob_x),
            Err(BoundsError::OutOfBounds {
                coord: oob_x,
                dimensions: dims(5, 5),
            })
        );
        assert_eq!(
            board.true_cell(oob_y),
            Err(BoundsError::OutOfBounds {
                coord: oob_y,
                dimensions: dims(5, 5),
            })
        );
        assert_eq!(
            board.apply(oob_x, CellAction::Reveal),
            Err(BoundsError::OutOfBounds {
                coord: oob_x,
                dimensions: dims(5, 5),
            })
        );
    }

    #[test]
    fn test_from_mines_validation_and_fixed_opening() {
        let d = dims(5, 5);
        assert_eq!(
            Board::from_mines(d, [coord(5, 0)]),
            Err(BoardError::Bounds(BoundsError::OutOfBounds {
                coord: coord(5, 0),
                dimensions: d,
            }))
        );
        assert_eq!(
            Board::from_mines(d, [coord(1, 1), coord(1, 1)]),
            Err(BoardError::DuplicateMine { coord: coord(1, 1) })
        );

        let all_coords = (0..5).flat_map(|y| (0..5).map(move |x| coord(x, y)));
        assert_eq!(
            Board::from_mines(d, all_coords),
            Err(BoardError::NoSafeTiles { dimensions: d })
        );

        let mut fixed = Board::from_mines(d, [coord(0, 0)]).unwrap();
        assert_eq!(
            fixed.apply(coord(0, 0), CellAction::Reveal).unwrap(),
            StepOutcome::Updated {
                status: GameStatus::Lost {
                    exploded_at: coord(0, 0),
                }
            }
        );
    }

    #[test]
    fn test_fixed_layout_opening_rule() {
        let mut board = Board::builder()
            .dimensions(dims(5, 5))
            .mine_count(5)
            .seed(11)
            .opening(OpeningRule::FixedLayout)
            .build();
        let mine = board
            .true_cells()
            .find_map(|(c, cell)| matches!(cell, TrueCell::Mine).then_some(c))
            .unwrap();
        assert_eq!(
            board.apply(mine, CellAction::Reveal).unwrap(),
            StepOutcome::Updated {
                status: GameStatus::Lost { exploded_at: mine }
            }
        );
    }

    #[test]
    fn test_reveal_win_and_loss_lifecycle() {
        let mut win_board = Board::builder().dimensions(dims(5, 5)).mine_count(1).seed(11).build();
        let safe_coords: Vec<_> = win_board
            .true_cells()
            .filter_map(|(c, cell)| matches!(cell, TrueCell::Safe { .. }).then_some(c))
            .collect();
        let mine_coord = win_board
            .true_cells()
            .find_map(|(c, cell)| matches!(cell, TrueCell::Mine).then_some(c))
            .unwrap();

        for (idx, c) in safe_coords.iter().enumerate() {
            let outcome = win_board.apply(*c, CellAction::Reveal).unwrap();
            if idx + 1 == safe_coords.len() {
                assert_eq!(
                    outcome,
                    StepOutcome::Updated {
                        status: GameStatus::Won
                    }
                );
            } else {
                assert!(matches!(
                    outcome,
                    StepOutcome::Updated {
                        status: GameStatus::Playing { .. }
                    }
                ));
            }
        }
        assert_eq!(win_board.status(), GameStatus::Won);
        assert_eq!(
            win_board.apply(mine_coord, CellAction::Reveal).unwrap(),
            StepOutcome::NoChange
        );

        let mut lose_board = Board::builder().dimensions(dims(5, 5)).mine_count(1).seed(11).build();
        lose_board.apply(safe_coords[0], CellAction::Reveal).unwrap();
        let outcome = lose_board.apply(mine_coord, CellAction::Reveal).unwrap();
        assert_eq!(
            outcome,
            StepOutcome::Updated {
                status: GameStatus::Lost {
                    exploded_at: mine_coord,
                }
            }
        );
        assert_eq!(
            lose_board.apply(safe_coords[1], CellAction::Reveal).unwrap(),
            StepOutcome::NoChange
        );
    }

    #[test]
    fn test_first_click_relocation_is_uniform_and_preserves_marks() {
        let mut board = Board::builder().dimensions(dims(9, 9)).mine_count(20).seed(11).build();
        let mark_coord = coord(8, 8);
        board.apply(mark_coord, CellAction::SetMark(CellMark::Flagged)).unwrap();

        let first_click = coord(4, 4);
        board.apply(first_click, CellAction::Reveal).unwrap();

        assert!(matches!(board.true_cell(first_click).unwrap(), TrueCell::Safe { .. }));
        for n in board.neighbors(first_click) {
            assert!(matches!(board.true_cell(n).unwrap(), TrueCell::Safe { .. }));
        }
        assert_eq!(
            board
                .true_cells()
                .filter(|(_, cell)| matches!(cell, TrueCell::Mine))
                .count(),
            20
        );
        assert_eq!(board.player_cell(mark_coord).unwrap(), PlayerCell::Flagged);
        assert!(matches!(board.status(), GameStatus::Playing { flags_placed: 1, .. }));

        // Verify relocated mines are not deterministically clustered in top-left across seeds
        let mut relocated_outside_top_row = false;
        for seed in 1..20u64 {
            let mut b = Board::builder()
                .dimensions(dims(9, 9))
                .mine_count(15)
                .seed(seed)
                .build();
            b.apply(coord(0, 0), CellAction::Reveal).unwrap();
            let bottom_half_mines = b
                .true_cells()
                .filter(|(c, cell)| matches!(cell, TrueCell::Mine) && c.y().into_inner() >= 4)
                .count();
            if bottom_half_mines > 0 {
                relocated_outside_top_row = true;
                break;
            }
        }
        assert!(relocated_outside_top_row);
    }

    #[test]
    fn test_flood_fill_and_chord() {
        let mut empty = Board::builder().dimensions(dims(6, 6)).mine_count(0).seed(1).build();
        let flooded = empty.flood_fill(coord(0, 0)).unwrap();
        assert_eq!(flooded, 36);
        assert_eq!(empty.status(), GameStatus::Won);

        let wall = [coord(2, 0), coord(2, 1), coord(2, 2), coord(2, 3), coord(2, 4)];
        let mut board = Board::from_mines(dims(5, 5), wall).unwrap();
        let first_wave = board.flood_fill(coord(0, 0)).unwrap();
        assert_eq!(first_wave, 10);
        assert!(matches!(board.status(), GameStatus::Playing { .. }));

        // Reveal (3, 0) which has clue 2 from (2, 0) and (2, 1)
        board.apply(coord(3, 0), CellAction::Reveal).unwrap();
        assert_eq!(board.chord(coord(3, 0)).unwrap(), 0);

        board
            .apply(coord(2, 0), CellAction::SetMark(CellMark::Flagged))
            .unwrap();
        board
            .apply(coord(2, 1), CellAction::SetMark(CellMark::Flagged))
            .unwrap();
        let chorded = board.chord(coord(3, 0)).unwrap();
        assert_eq!(chorded, 3);
        assert!(matches!(board.status(), GameStatus::Playing { .. }));

        // Wrong flag around a clue causes chord to detonate a mine
        let mut wrong_flag_board = Board::from_mines(dims(5, 5), [coord(4, 4)]).unwrap();
        wrong_flag_board.apply(coord(4, 3), CellAction::Reveal).unwrap();
        wrong_flag_board
            .apply(coord(4, 2), CellAction::SetMark(CellMark::Flagged))
            .unwrap();
        assert!(wrong_flag_board.chord(coord(4, 3)).unwrap() >= 1);
        assert_eq!(
            wrong_flag_board.status(),
            GameStatus::Lost {
                exploded_at: coord(4, 4),
            }
        );
    }

    #[test]
    fn test_flag_chord_flags_forced_neighbors_and_ignores_ambiguous_clues() {
        // 5x5 with mines at (0, 0) and (2, 0); reveal (1, 1) which is clue 2
        let mut board = Board::from_mines(dims(5, 5), [coord(0, 0), coord(2, 0)]).unwrap();
        board.apply(coord(1, 1), CellAction::Reveal).unwrap();

        // Ambiguous initially: 8 unrevealed neighbors around clue 2 -> no-op
        assert_eq!(board.flag_chord(coord(1, 1)).unwrap(), 0);

        // Reveal all safe neighbors of (1, 1) except mines at (0, 0) and (2, 0)
        for c in [
            coord(1, 0),
            coord(0, 1),
            coord(2, 1),
            coord(0, 2),
            coord(1, 2),
            coord(2, 2),
        ] {
            board.apply(c, CellAction::Reveal).unwrap();
        }

        // Clue 2 with 2 unrevealed & 0 flags -> flags both mines
        assert_eq!(board.flag_chord(coord(1, 1)).unwrap(), 2);
        assert_eq!(board.player_cell(coord(0, 0)).unwrap(), PlayerCell::Flagged);
        assert_eq!(board.player_cell(coord(2, 0)).unwrap(), PlayerCell::Flagged);

        // Already satisfied clue -> no-op
        assert_eq!(board.flag_chord(coord(1, 1)).unwrap(), 0);

        // 1 flag + 1 question mark -> flags the question mark tile
        board
            .apply(coord(2, 0), CellAction::SetMark(CellMark::Question))
            .unwrap();
        assert_eq!(board.flag_chord(coord(1, 1)).unwrap(), 1);
        assert_eq!(board.player_cell(coord(2, 0)).unwrap(), PlayerCell::Flagged);
    }

    #[test]
    fn test_marking_and_cycling() {
        let mut board = Board::builder().dimensions(dims(5, 5)).mine_count(0).seed(1).build();
        let target = coord(2, 2);

        assert_eq!(board.player_cell(target).unwrap(), PlayerCell::Unrevealed);
        assert_eq!(
            board.apply(target, CellAction::CycleMark).unwrap(),
            StepOutcome::Updated {
                status: GameStatus::Playing {
                    remaining_safe_tiles: 25,
                    flags_placed: 1,
                }
            }
        );
        assert_eq!(board.player_cell(target).unwrap(), PlayerCell::Flagged);
        assert_eq!(board.apply(target, CellAction::Reveal).unwrap(), StepOutcome::NoChange);

        assert_eq!(
            board.apply(target, CellAction::CycleMark).unwrap(),
            StepOutcome::Updated {
                status: GameStatus::Playing {
                    remaining_safe_tiles: 25,
                    flags_placed: 0,
                }
            }
        );
        assert_eq!(board.player_cell(target).unwrap(), PlayerCell::Question);

        assert_eq!(
            board.apply(target, CellAction::SetMark(CellMark::Unmarked)).unwrap(),
            StepOutcome::Updated {
                status: GameStatus::Playing {
                    remaining_safe_tiles: 25,
                    flags_placed: 0,
                }
            }
        );
        assert_eq!(board.player_cell(target).unwrap(), PlayerCell::Unrevealed);
        assert_eq!(
            board.apply(target, CellAction::SetMark(CellMark::Unmarked)).unwrap(),
            StepOutcome::NoChange
        );
    }

    #[test]
    fn test_cell_iterators_match_single_cell_getters() {
        let mut board = Board::builder().dimensions(dims(6, 7)).mine_count(8).seed(5).build();
        let first_safe = board
            .true_cells()
            .find_map(|(c, cell)| matches!(cell, TrueCell::Safe { .. }).then_some(c))
            .unwrap();
        board.apply(first_safe, CellAction::Reveal).unwrap();

        let player_vec: Vec<_> = board.player_cells().collect();
        let true_vec: Vec<_> = board.true_cells().collect();

        assert_eq!(player_vec.len(), 42);
        assert_eq!(true_vec.len(), 42);
        for (c, cell) in player_vec {
            assert_eq!(board.player_cell(c).unwrap(), cell);
        }
        for (c, cell) in true_vec {
            assert_eq!(board.true_cell(c).unwrap(), cell);
        }
    }

    #[test]
    fn test_copy_marks_from_and_flood_fill_edge_cases() {
        let mut source = Board::from_mines(dims(5, 5), [coord(4, 4)]).unwrap();
        source
            .apply(coord(4, 4), CellAction::SetMark(CellMark::Flagged))
            .unwrap();
        source
            .apply(coord(4, 3), CellAction::SetMark(CellMark::Question))
            .unwrap();
        source
            .apply(coord(0, 0), CellAction::SetMark(CellMark::Flagged))
            .unwrap();

        let mut target = Board::from_mines(dims(5, 5), [coord(4, 4)]).unwrap();
        target.apply(coord(0, 0), CellAction::Reveal).unwrap();
        target.copy_marks_from(&source);

        assert!(matches!(
            target.player_cell(coord(0, 0)).unwrap(),
            PlayerCell::Revealed { .. }
        ));
        assert_eq!(target.player_cell(coord(4, 4)).unwrap(), PlayerCell::Flagged);
        assert_eq!(target.player_cell(coord(4, 3)).unwrap(), PlayerCell::Question);
        assert!(matches!(target.status(), GameStatus::Playing { flags_placed: 1, .. }));

        // Calling flood_fill on an already-revealed 0 cell still floods unrevealed neighbors
        let flooded = target.flood_fill(coord(0, 0)).unwrap();
        assert_eq!(flooded, 23);
        assert_eq!(target.status(), GameStatus::Won);

        // Mismatched dimensions are a no-op
        let mut other = Board::from_mines(dims(6, 5), [coord(4, 4)]).unwrap();
        other.copy_marks_from(&source);
        assert_eq!(other.player_cell(coord(4, 4)).unwrap(), PlayerCell::Unrevealed);
    }
}
