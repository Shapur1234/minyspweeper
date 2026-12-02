//! Top-level error enum for [`minysweeper_lib`](crate)

use thiserror::Error;

use crate::board::BoardError;
#[cfg(feature = "pattern")]
use crate::pattern::PatternError;
#[cfg(feature = "solver")]
use crate::solver::SolverError;

/// Unified error type returned across library modules
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum MinysweeperError {
    /// Board construction or bounds error
    #[error("Board error - {0}")]
    Board(#[from] BoardError),
    /// Pattern construction, parsing, or compilation error
    #[cfg(feature = "pattern")]
    #[error("Pattern error - {0}")]
    Pattern(#[from] PatternError),
    /// Constraint solver error
    #[cfg(feature = "solver")]
    #[error("Solver error - {0}")]
    Solver(#[from] SolverError),
}
