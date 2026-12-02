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

pub use compiled::{CompiledPattern, DynamicPatternSet, PatternMatch, PatternTerm};
pub use error::{ParsePatternError, PatternError};
pub use pattern::{DynamicPattern, PatternAnchor, PatternDim};
pub use predicate::{CellPredicate, PredicateOp};
pub use rule::{BuiltinMatchCounts, BuiltinRule, PatternRule, RuleAction, RuleMatch, standard_patterns};
pub use scan::{DynamicSetScanMatches, ScanMatches};
