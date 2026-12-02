//! Typed error enum for the constraint solver

use thiserror::Error;

/// Errors returned by constraint solving
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum SolverError {
    /// Board clues or flags are mutually contradictory
    #[error("Board state contains contradictory constraints")]
    Contradiction,
}
