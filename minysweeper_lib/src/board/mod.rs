//! Board representation and core game logic

#[allow(
    clippy::module_inception,
    reason = "Private implementation module re-exported by mod.rs"
)]
mod board;
mod error;
mod state;
mod types;

pub use board::Board;
pub use error::BoundsError;
pub use state::{CellAction, CellMark, GameStatus, PlayerCell, StepOutcome, TrueCell};
pub use types::{BoardHeight, BoardWidth, Coord, CoordX, CoordY, Dimensions, MineCount};
