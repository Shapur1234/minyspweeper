//! Core minesweeper [`Board`]

use std::simd::{Mask, Select, Simd, cmp::SimdPartialEq};

use bitfield_struct::bitfield;
use rand::{RngExt, SeedableRng, rngs::SysRng};
use rand_chacha::ChaCha8Rng;

use crate::board::{
    error::BoundsError,
    state::{CellAction, CellMark, GameStatus, PlayerCell, StepOutcome, TrueCell},
    types::{Coord, CoordX, CoordY, Dimensions, MineCount},
};

const HALO: usize = 7;
const GRID_DIM: usize = 64;
const MAX_PLAYABLE_CELLS: usize = 50 * 50;
const MAX_NO_GUESS_ATTEMPTS: u64 = 256;

const PLAYER_OOB: u8 = 9;
const PLAYER_UNREVEALED: u8 = 10;
const PLAYER_QUESTION: u8 = 11;
const PLAYER_FLAGGED: u8 = 12;

const OUT_OF_BOUNDS_CELL: Cell = Cell::new().with_mark(None);
const OUT_OF_BOUNDS_BYTE: u8 = OUT_OF_BOUNDS_CELL.into_bits();

/// 8-bit packed cell storing ground-truth and player-visible fields separately
#[bitfield(u8)]
#[derive(PartialEq, Eq)]
struct Cell {
    #[bits(4)]
    adjacent_mines: MineCount,
    is_mine: bool,
    is_revealed: bool,
    #[bits(2, from = CellMark::from_bits, into = CellMark::into_bits)]
    mark: Option<CellMark>,
}

impl Cell {
    /// Computes the player-visible [`PlayerCell`] from the packed fields
    const fn player_cell(self) -> PlayerCell {
        let Some(mark) = self.mark() else {
            return PlayerCell::OutOfBounds;
        };
        if self.is_revealed() {
            return PlayerCell::Revealed {
                adjacent_mines: self.adjacent_mines(),
            };
        }
        match mark {
            CellMark::Unmarked => PlayerCell::Unrevealed,
            CellMark::Flagged => PlayerCell::Flagged,
            CellMark::Question => PlayerCell::Question,
        }
    }

    /// Computes the ground-truth [`TrueCell`] from the packed fields
    const fn true_cell(self) -> TrueCell {
        if self.mark().is_none() {
            return TrueCell::OutOfBounds;
        }
        if self.is_mine() {
            TrueCell::Mine
        } else {
            TrueCell::Safe {
                adjacent_mines: self.adjacent_mines(),
            }
        }
    }
}

/// 64-byte cache-line-aligned `64 × 64` backing grid with `HALO = 7`
#[repr(align(64))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct RawGrid([[Cell; GRID_DIM]; GRID_DIM]);

impl RawGrid {
    const fn out_of_bounds() -> Self {
        Self([[OUT_OF_BOUNDS_CELL; GRID_DIM]; GRID_DIM])
    }
}

/// Minesweeper board storing ground-truth and player state in packed [`Cell`] bytes
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Board {
    dimensions: Dimensions,
    mine_count: u16,
    seed: Option<u64>,
    no_guessing: bool,
    grid: RawGrid,
    status: GameStatus,
    has_revealed: bool,
}

#[bon::bon]
impl Board {
    /// Generates a new [`Board`] with random `ChaCha8Rng` mine placement, optional seed, and optional no-guessing mode
    #[builder]
    #[must_use]
    pub fn new(
        #[builder(default)] dimensions: Dimensions,
        #[builder(default = 10)] mine_count: u16,
        seed: Option<u64>,
        #[builder(default = false)] no_guessing: bool,
    ) -> Self {
        let total_cells = dimensions.cell_count();
        let actual_mines = mine_count.min(total_cells.saturating_sub(1));

        let mut rng = make_rng(seed);
        let grid = generate_grid(dimensions, actual_mines, &mut rng, &[]);
        let status = GameStatus::Playing {
            remaining_safe_tiles: total_cells - actual_mines,
            flags_placed: 0,
        };

        Self {
            dimensions,
            mine_count: actual_mines,
            seed,
            no_guessing,
            grid,
            status,
            has_revealed: false,
        }
    }
}

impl Board {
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

    /// Returns `true` if the board is configured for no-guessing mode
    #[must_use]
    pub const fn is_no_guessing(&self) -> bool {
        self.no_guessing
    }

    /// Returns the current [`GameStatus`]
    #[must_use]
    pub const fn status(&self) -> GameStatus {
        self.status
    }

    /// Returns the player-visible cell state at `coord`
    ///
    /// # Errors
    ///
    /// Returns [`BoundsError::OutOfBounds`] if `coord` lies outside the playable board
    pub fn player_cell(&self, coord: Coord) -> Result<PlayerCell, BoundsError> {
        let (gx, gy) = self.backing_coords(coord)?;
        Ok(self.grid.0[gy][gx].player_cell())
    }

    /// Returns the ground-truth cell state at `coord`
    ///
    /// # Errors
    ///
    /// Returns [`BoundsError::OutOfBounds`] if `coord` lies outside the playable board
    pub fn true_cell(&self, coord: Coord) -> Result<TrueCell, BoundsError> {
        let (gx, gy) = self.backing_coords(coord)?;
        Ok(self.grid.0[gy][gx].true_cell())
    }

    /// Applies a [`CellAction`] to the cell at `coord`
    ///
    /// # Errors
    ///
    /// Returns [`BoundsError::OutOfBounds`] if `coord` lies outside the playable board
    pub fn apply(&mut self, coord: Coord, action: CellAction) -> Result<StepOutcome, BoundsError> {
        let (gx, gy) = self.backing_coords(coord)?;
        let GameStatus::Playing {
            remaining_safe_tiles,
            mut flags_placed,
        } = self.status
        else {
            return Ok(StepOutcome::NoChange);
        };

        let slot = &mut self.grid.0[gy][gx];
        let outcome = match action {
            CellAction::Reveal => self.apply_reveal(coord, gx, gy, remaining_safe_tiles, flags_placed),
            CellAction::SetMark(mark) => {
                apply_mark(slot, mark, &mut flags_placed).map_or(StepOutcome::NoChange, |()| {
                    self.status = GameStatus::Playing {
                        remaining_safe_tiles,
                        flags_placed,
                    };
                    StepOutcome::Updated { status: self.status }
                })
            }
            CellAction::CycleMark => {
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
                    yield (coord, row[usize::from(x) + HALO].player_cell());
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
                    yield (coord, row[usize::from(x) + HALO].true_cell());
                }
            }
        }
    }

    /// Returns a 64-byte row of player-visible state codes (`0..=12`), stripping mine bits
    #[must_use]
    pub(crate) fn sanitized_row(&self, backing_row: usize) -> Simd<u8, 64> {
        let raw = Simd::<u8, 64>::from_array(self.grid.0[backing_row].map(Cell::into_bits));
        let is_revealed = (raw & Simd::splat(0x20)).simd_ne(Simd::splat(0));
        let revealed_val = raw & Simd::splat(0x0F);

        let mark_bits = raw & Simd::splat(0xC0);
        let hidden_val = mark_bits
            .simd_eq(Simd::splat(0xC0))
            .select(Simd::splat(PLAYER_OOB), Simd::splat(PLAYER_UNREVEALED));
        let hidden_val = mark_bits
            .simd_eq(Simd::splat(0x40))
            .select(Simd::splat(PLAYER_FLAGGED), hidden_val);
        let hidden_val = mark_bits
            .simd_eq(Simd::splat(0x80))
            .select(Simd::splat(PLAYER_QUESTION), hidden_val);

        is_revealed.select(revealed_val, hidden_val)
    }

    /// Iterates over all in-bounds 8-connected neighbors of `coord`
    pub(crate) fn neighbors(&self, coord: Coord) -> impl Iterator<Item = Coord> + '_ {
        let width = i16::from(self.dimensions.width().into_inner());
        let height = i16::from(self.dimensions.height().into_inner());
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

    fn backing_coords(&self, coord: Coord) -> Result<(usize, usize), BoundsError> {
        let x = coord.x().into_inner();
        let y = coord.y().into_inner();
        if x < self.dimensions.width().into_inner() && y < self.dimensions.height().into_inner() {
            Ok((usize::from(x) + HALO, usize::from(y) + HALO))
        } else {
            Err(BoundsError::OutOfBounds {
                coord,
                dimensions: self.dimensions,
            })
        }
    }

    fn apply_reveal(
        &mut self,
        coord: Coord,
        gx: usize,
        gy: usize,
        remaining_safe_tiles: u16,
        flags_placed: u16,
    ) -> StepOutcome {
        let slot = self.grid.0[gy][gx];
        if slot.is_revealed() || matches!(slot.mark(), Some(CellMark::Flagged) | None) {
            return StepOutcome::NoChange;
        }

        if !self.has_revealed {
            self.has_revealed = true;
            if self.no_guessing && remaining_safe_tiles > 0 {
                self.generate_no_guessing_layout(coord);
            } else if remaining_safe_tiles > 0 {
                self.ensure_safe_opening(coord);
            }
        }

        let slot = &mut self.grid.0[gy][gx];
        if slot.is_mine() {
            self.status = GameStatus::Lost { exploded_at: coord };
            return StepOutcome::Updated { status: self.status };
        }

        slot.set_is_revealed(true);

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

        let mut safe_zone = Vec::with_capacity(9);
        safe_zone.push(first_click);
        safe_zone.extend(self.neighbors(first_click));

        let clear_neighbors =
            total_cells.saturating_sub(u16::try_from(safe_zone.len()).unwrap_or(9)) >= self.mine_count;
        let protected: &[Coord] = if clear_neighbors {
            &safe_zone
        } else {
            core::slice::from_ref(&first_click)
        };

        let mut mine_flat = [0u8; GRID_DIM * GRID_DIM];
        let mut mines_to_move = 0usize;
        let mut free_slots = Vec::new();

        for (dy, row) in self.grid.0[HALO..HALO + height].iter().enumerate() {
            let row_idx = HALO + dy;
            for (dx, &cell) in row[HALO..HALO + width].iter().enumerate() {
                let col_idx = HALO + dx;
                let in_protected = protected
                    .iter()
                    .any(|c| usize::from(c.x().into_inner()) == dx && usize::from(c.y().into_inner()) == dy);
                if cell.is_mine() {
                    if in_protected {
                        mines_to_move += 1;
                    } else {
                        mine_flat[(row_idx << 6) | col_idx] = 1;
                    }
                } else if !in_protected {
                    free_slots.push((col_idx, row_idx));
                }
            }
        }

        if mines_to_move == 0 {
            return;
        }

        for &(col_idx, row_idx) in free_slots.iter().take(mines_to_move) {
            mine_flat[(row_idx << 6) | col_idx] = 1;
        }

        let mut new_grid = precompute_grid(&mine_flat, width, height);
        self.copy_marks_into(&mut new_grid);
        self.grid = new_grid;
    }

    fn generate_no_guessing_layout(&mut self, first_click: Coord) {
        let total_cells = self.dimensions.cell_count();
        let mut safe_zone = Vec::with_capacity(9);
        safe_zone.push(first_click);
        safe_zone.extend(self.neighbors(first_click));

        let excluded: &[Coord] =
            if total_cells.saturating_sub(u16::try_from(safe_zone.len()).unwrap_or(9)) >= self.mine_count {
                &safe_zone
            } else {
                core::slice::from_ref(&first_click)
            };

        let mut rng = make_rng(self.seed.map(|s| s.wrapping_add(1)));
        let mut fallback = None;

        for _ in 0..MAX_NO_GUESS_ATTEMPTS {
            let candidate_grid = generate_grid(self.dimensions, self.mine_count, &mut rng, excluded);
            let candidate = Self {
                dimensions: self.dimensions,
                mine_count: self.mine_count,
                seed: self.seed,
                no_guessing: false,
                grid: candidate_grid,
                status: GameStatus::Playing {
                    remaining_safe_tiles: total_cells - self.mine_count,
                    flags_placed: 0,
                },
                has_revealed: true,
            };
            if crate::solver::is_solvable_without_guessing(&candidate, first_click) {
                let mut final_grid = candidate_grid;
                self.copy_marks_into(&mut final_grid);
                self.grid = final_grid;
                return;
            }
            if fallback.is_none() {
                fallback = Some(candidate_grid);
            }
        }

        if let Some(mut final_grid) = fallback {
            self.copy_marks_into(&mut final_grid);
            self.grid = final_grid;
        }
    }

    fn copy_marks_into(&self, target: &mut RawGrid) {
        let width = usize::from(self.dimensions.width().into_inner());
        let height = usize::from(self.dimensions.height().into_inner());
        for (old_row, new_row) in self.grid.0[HALO..HALO + height]
            .iter()
            .zip(target.0[HALO..HALO + height].iter_mut())
        {
            for (&old_cell, new_cell) in old_row[HALO..HALO + width]
                .iter()
                .zip(new_row[HALO..HALO + width].iter_mut())
            {
                new_cell.set_mark(old_cell.mark());
            }
        }
    }
}

fn make_rng(seed: Option<u64>) -> ChaCha8Rng {
    match seed {
        Some(seed) => ChaCha8Rng::seed_from_u64(seed),
        None => ChaCha8Rng::try_from_rng(&mut SysRng).expect("OS RNG should be available"),
    }
}

fn generate_grid(dimensions: Dimensions, mine_count: u16, rng: &mut ChaCha8Rng, excluded: &[Coord]) -> RawGrid {
    let width = usize::from(dimensions.width().into_inner());
    let height = usize::from(dimensions.height().into_inner());
    let mut pool = [0u16; MAX_PLAYABLE_CELLS];
    let mut pool_len = 0usize;

    for y in 0..height {
        for x in 0..width {
            let is_excluded = excluded
                .iter()
                .any(|c| usize::from(c.x().into_inner()) == x && usize::from(c.y().into_inner()) == y);
            if !is_excluded {
                pool[pool_len] = u16::try_from(y * width + x).expect("MAX_PLAYABLE_CELLS fits in u16");
                pool_len += 1;
            }
        }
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

fn horizontal_row_sum(mine_flat: &[u8; GRID_DIM * GRID_DIM], gy: usize) -> Simd<u8, 64> {
    let base = gy * GRID_DIM;
    Simd::from_slice(&mine_flat[base - 1..base + 63])
        + Simd::from_slice(&mine_flat[base..base + 64])
        + Simd::from_slice(&mine_flat[base + 1..base + 65])
}

fn precompute_grid(mine_flat: &[u8; GRID_DIM * GRID_DIM], width: usize, height: usize) -> RawGrid {
    let mut grid = RawGrid::out_of_bounds();
    let in_bounds_col_mask: Mask<i8, 64> = Mask::from_bitmask(((1u64 << width) - 1) << HALO);
    let initial = (
        horizontal_row_sum(mine_flat, HALO - 1),
        horizontal_row_sum(mine_flat, HALO),
    );

    (HALO..HALO + height)
        .scan(initial, |(h_prev, h_cur), gy| {
            let base = gy * GRID_DIM;
            let h_next = horizontal_row_sum(mine_flat, gy + 1);
            let center = Simd::from_slice(&mine_flat[base..base + 64]);
            let adj = *h_prev + *h_cur + h_next - center;
            let playable_byte = adj | (center << Simd::splat(4));
            let row_bytes = in_bounds_col_mask.select(playable_byte, Simd::splat(OUT_OF_BOUNDS_BYTE));
            *h_prev = *h_cur;
            *h_cur = h_next;
            Some((gy, row_bytes.to_array().map(Cell::from_bits)))
        })
        .for_each(|(gy, row)| grid.0[gy] = row);

    grid
}

const fn next_cycle_mark(cell: Cell) -> Option<CellMark> {
    if cell.is_revealed() {
        return None;
    }
    match cell.mark() {
        Some(CellMark::Unmarked) => Some(CellMark::Flagged),
        Some(CellMark::Flagged) => Some(CellMark::Question),
        Some(CellMark::Question) => Some(CellMark::Unmarked),
        None => None,
    }
}

fn apply_mark(slot: &mut Cell, target: CellMark, flags_placed: &mut u16) -> Option<()> {
    if slot.is_revealed() {
        return None;
    }
    let current = slot.mark()?;
    if current == target {
        return None;
    }

    if current == CellMark::Flagged {
        *flags_placed -= 1;
    }
    if target == CellMark::Flagged {
        *flags_placed += 1;
    }

    slot.set_mark(Some(target));
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::types::{BoardHeight, BoardWidth};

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
    fn test_precompute_grid_known_patterns_and_halo() {
        let mut mine_flat = [0u8; GRID_DIM * GRID_DIM];
        // 3x3 ring of 8 mines centered at playable (2, 2) -> backing (9, 9)
        for dy in 0..3 {
            for dx in 0..3 {
                if dx == 1 && dy == 1 {
                    continue;
                }
                mine_flat[((HALO + 1 + dy) << 6) | (HALO + 1 + dx)] = 1;
            }
        }

        let grid = precompute_grid(&mine_flat, 5, 5);

        // Center has all 8 neighbors mined
        assert_eq!(
            grid.0[HALO + 2][HALO + 2].true_cell(),
            TrueCell::Safe {
                adjacent_mines: MineCount::try_new(8).unwrap(),
            }
        );
        assert_eq!(grid.0[HALO + 2][HALO + 2].player_cell(), PlayerCell::Unrevealed);

        // Playable (0, 0) touches only (1, 1)
        assert_eq!(
            grid.0[HALO][HALO].true_cell(),
            TrueCell::Safe {
                adjacent_mines: MineCount::try_new(1).unwrap(),
            }
        );

        // Playable (1, 1) is a mine
        assert_eq!(grid.0[HALO + 1][HALO + 1].true_cell(), TrueCell::Mine);

        // Halo cells outside [7..12) × [7..12) remain OutOfBounds
        for (gy, row) in grid.0.iter().enumerate() {
            for (gx, &cell) in row.iter().enumerate() {
                let in_playable = (HALO..HALO + 5).contains(&gx) && (HALO..HALO + 5).contains(&gy);
                if !in_playable {
                    assert_eq!(cell, OUT_OF_BOUNDS_CELL, "halo corrupted at ({gx}, {gy})");
                }
            }
        }
    }

    #[test]
    fn test_precompute_grid_max_board_corners_preserve_halo() {
        let mut mine_flat = [0u8; GRID_DIM * GRID_DIM];
        let corners = [(0, 0), (49, 0), (0, 49), (49, 49)];
        for (x, y) in corners {
            mine_flat[((HALO + y) << 6) | (HALO + x)] = 1;
        }

        let grid = precompute_grid(&mine_flat, 50, 50);

        assert_eq!(grid.0[HALO][HALO].true_cell(), TrueCell::Mine);
        assert_eq!(
            grid.0[HALO][HALO + 1].true_cell(),
            TrueCell::Safe {
                adjacent_mines: MineCount::try_new(1).unwrap(),
            }
        );
        assert_eq!(
            grid.0[HALO + 49][HALO + 48].true_cell(),
            TrueCell::Safe {
                adjacent_mines: MineCount::try_new(1).unwrap(),
            }
        );
        assert_eq!(grid.0[HALO - 1][HALO], OUT_OF_BOUNDS_CELL);
        assert_eq!(grid.0[HALO + 50][HALO + 49], OUT_OF_BOUNDS_CELL);
        assert_eq!(grid.0[HALO][HALO - 1], OUT_OF_BOUNDS_CELL);
        assert_eq!(grid.0[HALO + 49][HALO + 50], OUT_OF_BOUNDS_CELL);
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
        // First click is guaranteed safe and wins immediately when 24/25 tiles are mines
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
        // Reveal a safe cell first so the subsequent mine click is not relocated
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
    fn test_first_click_mine_is_moved_to_safety() {
        let mut board = Board::builder().dimensions(dims(5, 5)).mine_count(5).seed(11).build();
        let initial_mine = board
            .true_cells()
            .find_map(|(c, cell)| matches!(cell, TrueCell::Mine).then_some(c))
            .unwrap();

        let outcome = board.apply(initial_mine, CellAction::Reveal).unwrap();
        assert!(matches!(
            outcome,
            StepOutcome::Updated {
                status: GameStatus::Playing { .. }
            }
        ));
        assert!(matches!(board.true_cell(initial_mine).unwrap(), TrueCell::Safe { .. }));
        assert!(matches!(
            board.player_cell(initial_mine).unwrap(),
            PlayerCell::Revealed { .. }
        ));
        assert_eq!(
            board
                .true_cells()
                .filter(|(_, cell)| matches!(cell, TrueCell::Mine))
                .count(),
            5
        );
    }

    #[test]
    fn test_no_guessing_board_is_solvable_from_first_click() {
        let mut board = Board::builder()
            .dimensions(dims(9, 9))
            .mine_count(10)
            .seed(42)
            .no_guessing(true)
            .build();
        assert!(board.is_no_guessing());

        let start = coord(4, 4);
        board.apply(start, CellAction::Reveal).unwrap();

        // Reconstruct an unrevealed copy with the finalized mine layout to verify solvability
        let mut verify_board = Board {
            dimensions: board.dimensions,
            mine_count: board.mine_count,
            seed: board.seed,
            no_guessing: false,
            grid: board.grid,
            status: GameStatus::Playing {
                remaining_safe_tiles: board.dimensions.cell_count() - board.mine_count,
                flags_placed: 0,
            },
            has_revealed: true,
        };
        for row in &mut verify_board.grid.0[HALO..HALO + 9] {
            for cell in &mut row[HALO..HALO + 9] {
                cell.set_is_revealed(false);
                cell.set_mark(Some(CellMark::Unmarked));
            }
        }
        assert!(crate::solver::is_solvable_without_guessing(&verify_board, start));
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
        // Flagged cells cannot be revealed until unmarked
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
}
