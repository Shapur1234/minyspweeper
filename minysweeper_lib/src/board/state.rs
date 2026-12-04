//! Cell states, actions, marks, and game lifecycle enums

use crate::board::types::{Coord, MineCount};

/// Player-visible state of a single cell
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PlayerCell {
    /// Revealed safe cell with its adjacent mine count
    Revealed {
        /// Number of adjacent mines (`0..=8`)
        adjacent_mines: MineCount,
    },
    /// Unrevealed and unmarked cell
    Unrevealed,
    /// Unrevealed cell marked with a question mark
    Question,
    /// Unrevealed cell marked with a flag
    Flagged,
    /// Halo sentinel outside the playable board
    OutOfBounds,
}

/// Ground-truth state of a single cell
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TrueCell {
    /// Safe cell with its precomputed adjacent mine count
    Safe {
        /// Number of adjacent mines (`0..=8`)
        adjacent_mines: MineCount,
    },
    /// Cell containing a mine
    Mine,
    /// Halo sentinel outside the playable board
    OutOfBounds,
}

/// Mark applied to an unrevealed cell
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CellMark {
    /// Clear any mark on the cell
    Unmarked,
    /// Place a mine flag on the cell
    Flagged,
    /// Place a question mark on the cell
    Question,
}

impl CellMark {
    pub(crate) const fn from_bits(bits: u8) -> Option<Self> {
        match bits {
            0 => Some(Self::Unmarked),
            1 => Some(Self::Flagged),
            2 => Some(Self::Question),
            3 => None,
            _ => unreachable!(),
        }
    }

    pub(crate) const fn into_bits(mark: Option<Self>) -> u8 {
        match mark {
            Some(Self::Unmarked) => 0,
            Some(Self::Flagged) => 1,
            Some(Self::Question) => 2,
            None => 3,
        }
    }
}

/// Action applied to a single board cell
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CellAction {
    /// Reveal the cell
    Reveal,
    /// Set an explicit mark on an unrevealed cell
    SetMark(CellMark),
    /// Cycle the mark on an unrevealed cell (`Unrevealed -> Flagged -> Question -> Unrevealed`)
    CycleMark,
}

/// Current lifecycle status of a minesweeper game
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum GameStatus {
    /// Game is in progress
    Playing {
        /// Number of unrevealed safe tiles remaining
        remaining_safe_tiles: u16,
        /// Number of flags currently placed
        flags_placed: u16,
    },
    /// All safe tiles have been revealed
    Won,
    /// A mine was revealed
    Lost {
        /// Coordinate of the mine that ended the game
        exploded_at: Coord,
    },
}

/// Outcome of a [`CellAction`]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum StepOutcome {
    /// Action had no effect on the board state
    NoChange,
    /// Action updated the board state
    Updated {
        /// Updated game status after the action
        status: GameStatus,
    },
}
