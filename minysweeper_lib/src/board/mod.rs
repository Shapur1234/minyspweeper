//! Board representation and core game logic

#[allow(
    clippy::module_inception,
    reason = "Private implementation module re-exported by mod.rs"
)]
mod board;
mod cell;
mod error;
mod state;
mod types;

pub use board::Board;
#[cfg(feature = "pattern")]
pub(crate) use cell::HALO;
#[cfg(any(feature = "pattern", feature = "solver"))]
pub(crate) use cell::MAX_PLAYABLE_CELLS;
#[cfg(feature = "solver")]
pub(crate) use cell::{PLAYER_FLAGGED, PLAYER_QUESTION, PLAYER_UNREVEALED};
pub use error::{BoardError, BoundsError};
pub use state::{CellAction, CellMark, GameStatus, OpeningRule, PlayerCell, StepOutcome, TrueCell};
pub use types::{BoardHeight, BoardWidth, Coord, CoordX, CoordY, Dimensions, MineCount};
