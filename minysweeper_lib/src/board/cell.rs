//! 4+4 nibble tile encoding and 64-byte aligned `64 × 64` backing grid

use std::simd::{Mask, Select, Simd, cmp::SimdPartialEq};

use crate::board::{
    state::{CellMark, PlayerCell, TrueCell},
    types::MineCount,
};

pub(crate) const HALO: usize = 7;
pub(crate) const GRID_DIM: usize = 64;
pub(crate) const MAX_PLAYABLE_CELLS: usize = 50 * 50;

const TRUTH_MINE: u8 = 9;
const TRUTH_OUT_OF_BOUNDS: u8 = 0x0F;

pub(crate) const PLAYER_OUT_OF_BOUNDS: u8 = 9;
pub(crate) const PLAYER_UNREVEALED: u8 = 10;
pub(crate) const PLAYER_QUESTION: u8 = 11;
pub(crate) const PLAYER_FLAGGED: u8 = 12;

const OUT_OF_BOUNDS_BYTE: u8 = (TRUTH_OUT_OF_BOUNDS << 4) | PLAYER_OUT_OF_BOUNDS;

/// 64-byte cache-line-aligned `64 × 64` grid storing `(truth << 4) | player` nibbles
#[repr(align(64))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RawGrid(pub(crate) [[u8; GRID_DIM]; GRID_DIM]);

impl RawGrid {
    pub(crate) const fn out_of_bounds() -> Self {
        Self([[OUT_OF_BOUNDS_BYTE; GRID_DIM]; GRID_DIM])
    }

    #[cfg(feature = "pattern")]
    #[inline]
    pub(crate) fn sanitized_row(&self, backing_row: usize) -> Simd<u8, 64> {
        Simd::<u8, 64>::from_array(self.0[backing_row]) & Simd::splat(0x0F)
    }

    #[cfg(feature = "solver")]
    #[inline]
    pub(crate) const fn raw_player_nibble(&self, x: u8, y: u8) -> u8 {
        self.0[(y as usize) + HALO][(x as usize) + HALO] & 0x0F
    }

    pub(crate) fn copy_marks_from(&mut self, source: &Self, width: usize, height: usize) -> u16 {
        let mut flags_placed = 0u16;
        for (source_row, target_row) in source.0[HALO..HALO + height]
            .iter()
            .zip(self.0[HALO..HALO + height].iter_mut())
        {
            for (&source_byte, target_byte) in source_row[HALO..HALO + width]
                .iter()
                .zip(target_row[HALO..HALO + width].iter_mut())
            {
                if is_revealed(*target_byte) {
                    continue;
                }
                if let Some(mark) = current_mark(source_byte) {
                    *target_byte = with_mark(*target_byte, mark);
                    if mark == CellMark::Flagged {
                        flags_placed += 1;
                    }
                } else if is_flagged(*target_byte) {
                    flags_placed += 1;
                }
            }
        }
        flags_placed
    }
}

pub(crate) const fn player_cell(byte: u8) -> PlayerCell {
    match byte & 0x0F {
        adjacent @ 0..=8 => PlayerCell::Revealed {
            adjacent_mines: MineCount::from_nibble(adjacent),
        },
        PLAYER_OUT_OF_BOUNDS => PlayerCell::OutOfBounds,
        PLAYER_UNREVEALED => PlayerCell::Unrevealed,
        PLAYER_QUESTION => PlayerCell::Question,
        PLAYER_FLAGGED => PlayerCell::Flagged,
        _ => unreachable!(),
    }
}

pub(crate) const fn true_cell(byte: u8) -> TrueCell {
    match byte >> 4 {
        adjacent @ 0..=8 => TrueCell::Safe {
            adjacent_mines: MineCount::from_nibble(adjacent),
        },
        TRUTH_MINE => TrueCell::Mine,
        TRUTH_OUT_OF_BOUNDS => TrueCell::OutOfBounds,
        _ => unreachable!(),
    }
}

pub(crate) const fn is_mine(byte: u8) -> bool {
    (byte >> 4) == TRUTH_MINE
}

pub(crate) const fn is_revealed(byte: u8) -> bool {
    (byte & 0x0F) <= 8
}

pub(crate) const fn is_flagged(byte: u8) -> bool {
    (byte & 0x0F) == PLAYER_FLAGGED
}

pub(crate) const fn is_clickable(byte: u8) -> bool {
    let low = byte & 0x0F;
    low == PLAYER_UNREVEALED || low == PLAYER_QUESTION
}

pub(crate) const fn reveal_safe(byte: u8) -> u8 {
    (byte & 0xF0) | (byte >> 4)
}

pub(crate) const fn current_mark(byte: u8) -> Option<CellMark> {
    match byte & 0x0F {
        PLAYER_UNREVEALED => Some(CellMark::Unmarked),
        PLAYER_FLAGGED => Some(CellMark::Flagged),
        PLAYER_QUESTION => Some(CellMark::Question),
        _ => None,
    }
}

pub(crate) const fn with_mark(byte: u8, mark: CellMark) -> u8 {
    let low = match mark {
        CellMark::Unmarked => PLAYER_UNREVEALED,
        CellMark::Flagged => PLAYER_FLAGGED,
        CellMark::Question => PLAYER_QUESTION,
    };
    (byte & 0xF0) | low
}

pub(crate) const fn next_cycle_mark(byte: u8) -> Option<CellMark> {
    match byte & 0x0F {
        PLAYER_UNREVEALED => Some(CellMark::Flagged),
        PLAYER_FLAGGED => Some(CellMark::Question),
        PLAYER_QUESTION => Some(CellMark::Unmarked),
        _ => None,
    }
}

fn horizontal_row_sum(mine_flat: &[u8; GRID_DIM * GRID_DIM], backing_row: usize) -> Simd<u8, 64> {
    let base = backing_row * GRID_DIM;
    let row = Simd::<u8, 64>::from_slice(&mine_flat[base..base + 64]);
    row.shift_elements_right::<1>(0) + row + row.shift_elements_left::<1>(0)
}

pub(crate) fn precompute_grid(mine_flat: &[u8; GRID_DIM * GRID_DIM], width: usize, height: usize) -> RawGrid {
    let mut grid = RawGrid::out_of_bounds();
    let in_bounds_col_mask: Mask<i8, 64> = Mask::from_bitmask(((1u64 << width) - 1) << HALO);
    let initial = (
        horizontal_row_sum(mine_flat, HALO - 1),
        horizontal_row_sum(mine_flat, HALO),
    );

    (HALO..HALO + height)
        .scan(initial, |(prev_sum, cur_sum), backing_row| {
            let base = backing_row * GRID_DIM;
            let next_sum = horizontal_row_sum(mine_flat, backing_row + 1);
            let center = Simd::from_slice(&mine_flat[base..base + 64]);
            let adjacent = *prev_sum + *cur_sum + next_sum - center;
            let truth = center.simd_ne(Simd::splat(0)).select(Simd::splat(TRUTH_MINE), adjacent);
            let playable_byte = (truth << Simd::splat(4)) | Simd::splat(PLAYER_UNREVEALED);
            let row_bytes = in_bounds_col_mask.select(playable_byte, Simd::splat(OUT_OF_BOUNDS_BYTE));
            *prev_sum = *cur_sum;
            *cur_sum = next_sum;
            Some((backing_row, row_bytes.to_array()))
        })
        .for_each(|(backing_row, row)| grid.0[backing_row] = row);

    grid
}

#[cfg(test)]
mod tests {
    use super::*;

    const _: () = assert!(size_of::<RawGrid>() == 4096);
    const _: () = assert!(align_of::<RawGrid>() == 64);

    #[test]
    fn test_nibble_encoding_roundtrips() {
        for adjacent in 0..=8u8 {
            let unrevealed = (adjacent << 4) | PLAYER_UNREVEALED;
            assert_eq!(
                true_cell(unrevealed),
                TrueCell::Safe {
                    adjacent_mines: MineCount::from_nibble(adjacent),
                }
            );
            assert_eq!(player_cell(unrevealed), PlayerCell::Unrevealed);
            assert!(!is_mine(unrevealed));
            assert!(!is_revealed(unrevealed));

            let revealed = reveal_safe(unrevealed);
            assert!(is_revealed(revealed));
            assert_eq!(
                player_cell(revealed),
                PlayerCell::Revealed {
                    adjacent_mines: MineCount::from_nibble(adjacent),
                }
            );
            assert_eq!(true_cell(revealed), true_cell(unrevealed));
        }

        let mine = (TRUTH_MINE << 4) | PLAYER_FLAGGED;
        assert!(is_mine(mine));
        assert!(is_flagged(mine));
        assert_eq!(true_cell(mine), TrueCell::Mine);
        assert_eq!(player_cell(mine), PlayerCell::Flagged);

        assert_eq!(true_cell(OUT_OF_BOUNDS_BYTE), TrueCell::OutOfBounds);
        assert_eq!(player_cell(OUT_OF_BOUNDS_BYTE), PlayerCell::OutOfBounds);
    }

    #[cfg(feature = "pattern")]
    #[test]
    fn test_sanitized_row_strips_truth_nibble() {
        let mut grid = RawGrid::out_of_bounds();
        grid.0[HALO][HALO] = (TRUTH_MINE << 4) | PLAYER_UNREVEALED;
        grid.0[HALO][HALO + 1] = (TRUTH_MINE << 4) | PLAYER_FLAGGED;
        grid.0[HALO][HALO + 2] = (5 << 4) | PLAYER_QUESTION;
        grid.0[HALO][HALO + 3] = (3 << 4) | 3;

        let sanitized = grid.sanitized_row(HALO).to_array();
        assert_eq!(sanitized[HALO - 1], PLAYER_OUT_OF_BOUNDS);
        assert_eq!(sanitized[HALO], PLAYER_UNREVEALED);
        assert_eq!(sanitized[HALO + 1], PLAYER_FLAGGED);
        assert_eq!(sanitized[HALO + 2], PLAYER_QUESTION);
        assert_eq!(sanitized[HALO + 3], 3);
    }

    #[test]
    fn test_precompute_grid_known_patterns_and_halo() {
        let mut mine_flat = [0u8; GRID_DIM * GRID_DIM];
        for dy in 0..3 {
            for dx in 0..3 {
                if dx == 1 && dy == 1 {
                    continue;
                }
                mine_flat[((HALO + 1 + dy) << 6) | (HALO + 1 + dx)] = 1;
            }
        }

        let grid = precompute_grid(&mine_flat, 5, 5);
        assert_eq!(
            true_cell(grid.0[HALO + 2][HALO + 2]),
            TrueCell::Safe {
                adjacent_mines: MineCount::from_nibble(8),
            }
        );
        assert_eq!(player_cell(grid.0[HALO + 2][HALO + 2]), PlayerCell::Unrevealed);
        assert_eq!(
            true_cell(grid.0[HALO][HALO]),
            TrueCell::Safe {
                adjacent_mines: MineCount::from_nibble(1),
            }
        );
        assert_eq!(true_cell(grid.0[HALO + 1][HALO + 1]), TrueCell::Mine);

        for (gy, row) in grid.0.iter().enumerate() {
            for (gx, &byte) in row.iter().enumerate() {
                let in_playable = (HALO..HALO + 5).contains(&gx) && (HALO..HALO + 5).contains(&gy);
                if !in_playable {
                    assert_eq!(byte, OUT_OF_BOUNDS_BYTE, "halo corrupted at ({gx}, {gy})");
                }
            }
        }
    }

    #[test]
    fn test_precompute_grid_max_board_corners_preserve_halo() {
        let mut mine_flat = [0u8; GRID_DIM * GRID_DIM];
        for (x, y) in [(0, 0), (49, 0), (0, 49), (49, 49)] {
            mine_flat[((HALO + y) << 6) | (HALO + x)] = 1;
        }

        let grid = precompute_grid(&mine_flat, 50, 50);
        assert_eq!(true_cell(grid.0[HALO][HALO]), TrueCell::Mine);
        assert_eq!(
            true_cell(grid.0[HALO][HALO + 1]),
            TrueCell::Safe {
                adjacent_mines: MineCount::from_nibble(1),
            }
        );
        assert_eq!(
            true_cell(grid.0[HALO + 49][HALO + 48]),
            TrueCell::Safe {
                adjacent_mines: MineCount::from_nibble(1),
            }
        );
        assert_eq!(grid.0[HALO - 1][HALO], OUT_OF_BOUNDS_BYTE);
        assert_eq!(grid.0[HALO + 50][HALO + 49], OUT_OF_BOUNDS_BYTE);
        assert_eq!(grid.0[HALO][HALO - 1], OUT_OF_BOUNDS_BYTE);
        assert_eq!(grid.0[HALO + 49][HALO + 50], OUT_OF_BOUNDS_BYTE);
    }
}
