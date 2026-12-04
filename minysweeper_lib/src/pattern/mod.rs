//! Whole-row single-pass SIMD pattern authoring, compilation, scanning, and rules

mod compiled;
mod error;
#[allow(
    clippy::module_inception,
    reason = "Private implementation module re-exported by mod.rs"
)]
mod pattern;
mod predicate;
mod rule;
mod scan;

pub use compiled::{CompiledPattern, CompiledPatternSet, DynamicPatternSet, PatternMatch, PatternTerm};
pub use error::{ParsePatternError, PatternError};
pub use pattern::{DynamicPattern, Pattern, PatternAnchor, PatternDim};
pub use predicate::{CellPredicate, PredicateOp};
pub use rule::{
    BuiltinRule, PatternRule, RuleAction, RuleMatch, chording_patterns, flag_clear_mines_patterns, standard_patterns,
};
pub use scan::{DynamicSetScanMatches, ScanMatches, SetScanMatches};
