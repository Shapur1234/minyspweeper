//! 16-bit single-cell predicates and SIMD interval-lowering operations

use std::simd::{
    Mask, Simd,
    cmp::{SimdPartialEq, SimdPartialOrd},
};

use crate::board::MineCount;

const MAX_STATE: u8 = 12;

/// Bitmask predicate over the 13 player cell states (`0..=12`)
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CellPredicate(u16);

impl CellPredicate {
    /// Matches any cell state (`0..=12`)
    pub const ANY: Self = Self((1 << 13) - 1);
    /// Matches no cell state (unsatisfiable)
    pub const NONE: Self = Self(0);
    /// Matches any revealed cell (`0..=8`)
    pub const ANY_REVEALED: Self = Self((1 << 9) - 1);
    /// Matches any revealed cell or out-of-bounds wall (`0..=9`)
    pub const WALL_OR_REVEALED: Self = Self((1 << 10) - 1);
    /// Matches any clickable hidden cell (`Unrevealed | Question`, `10..=11`)
    pub const HIDDEN_CLICKABLE: Self = Self((1 << 10) | (1 << 11));
    /// Matches any marked hidden cell (`Question | Flagged`, `11..=12`)
    pub const ANY_MARKED: Self = Self((1 << 11) | (1 << 12));
    /// Matches any hidden cell (`Unrevealed | Question | Flagged`, `10..=12`)
    pub const ANY_HIDDEN: Self = Self((1 << 10) | (1 << 11) | (1 << 12));
    /// Matches an unrevealed unmarked cell (`10`)
    pub const UNREVEALED: Self = Self(1 << 10);
    /// Matches a question-marked cell (`11`)
    pub const QUESTION: Self = Self(1 << 11);
    /// Matches a flagged cell (`12`)
    pub const FLAGGED: Self = Self(1 << 12);
    /// Matches an out-of-bounds halo cell (`9`)
    pub const OUT_OF_BOUNDS: Self = Self(1 << 9);

    /// Matches an exact raw low-nibble state (`0..=12`)
    #[must_use]
    pub const fn exact(raw: u8) -> Self {
        if raw <= MAX_STATE { Self(1 << raw) } else { Self::NONE }
    }

    /// Matches a revealed cell with an exact adjacent mine count
    #[must_use]
    pub const fn revealed(mines: MineCount) -> Self {
        Self(1 << mines.into_inner())
    }

    /// Matches a revealed cell with adjacent mine count in `lo..=hi`
    #[must_use]
    pub const fn revealed_range(lo: MineCount, hi: MineCount) -> Self {
        let lo_val = lo.into_inner();
        let hi_val = hi.into_inner();
        if lo_val > hi_val {
            return Self::NONE;
        }
        let mut mask = 0u16;
        let mut idx = lo_val;
        while idx <= hi_val {
            mask |= 1 << idx;
            idx += 1;
        }
        Self(mask)
    }

    /// Returns the union (`self | other`) of two predicates
    #[must_use]
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    /// Returns the intersection (`self & other`) of two predicates
    #[must_use]
    pub const fn intersection(self, other: Self) -> Self {
        Self(self.0 & other.0)
    }

    /// Returns the complement (`!self`) over valid cell states (`0..=12`)
    #[must_use]
    pub const fn complement(self) -> Self {
        Self(Self::ANY.0 & !self.0)
    }

    /// Returns the underlying 16-bit mask
    #[must_use]
    pub const fn bits(self) -> u16 {
        self.0
    }

    /// Returns `true` if `raw` (`0..=12`) satisfies this predicate
    #[must_use]
    pub const fn matches_raw(self, raw: u8) -> bool {
        raw <= MAX_STATE && ((self.0 >> raw) & 1) != 0
    }
}

/// Lowered SIMD comparison operation for a [`CellPredicate`]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PredicateOp {
    /// Single equality check (`v == c`)
    Exact(u8),
    /// Upper-bounded check (`v <= hi`)
    AtMost(u8),
    /// Lower-bounded check (`v >= lo`)
    AtLeast(u8),
    /// Contiguous range check (`(v - lo) <= len`)
    Range {
        /// Inclusive lower bound
        lo: u8,
        /// Interval length (`hi - lo`)
        len: u8,
    },
    /// Single inequality check (`v != c`)
    NotExact(u8),
    /// Union of up to 7 disjoint `[lo, len]` intervals
    MultiRange {
        /// Number of active intervals (`0..=7`)
        count: u8,
        /// Array of `(lo, len)` pairs
        ranges: [(u8, u8); 7],
    },
}

impl PredicateOp {
    /// Lowers a [`CellPredicate`] into a minimal [`PredicateOp`]
    #[must_use]
    pub const fn from_predicate(predicate: CellPredicate) -> Self {
        let mask = predicate.bits() & CellPredicate::ANY.bits();
        let mut ranges = [(0u8, 0u8); 7];
        let mut count = 0usize;

        let mut i = 0u8;
        while i <= MAX_STATE {
            if ((mask >> i) & 1) != 0 {
                let lo = i;
                while i < MAX_STATE && ((mask >> (i + 1)) & 1) != 0 {
                    i += 1;
                }
                ranges[count] = (lo, i - lo);
                count += 1;
            }
            i += 1;
        }

        if count == 0 {
            return Self::MultiRange { count: 0, ranges };
        }

        if count == 1 {
            let (lo, len) = ranges[0];
            let hi = lo + len;
            if len == 0 {
                return Self::Exact(lo);
            }
            if lo == 0 {
                return Self::AtMost(hi);
            }
            if hi == MAX_STATE {
                return Self::AtLeast(lo);
            }
            return Self::Range { lo, len };
        }

        let complement = CellPredicate::ANY.bits() & !mask;
        if complement.is_power_of_two() {
            let excluded = complement.trailing_zeros();
            #[allow(clippy::cast_possible_truncation, reason = "complement has bits only in 0..=12")]
            return Self::NotExact(excluded as u8);
        }

        #[allow(clippy::cast_possible_truncation, reason = "at most 7 disjoint runs in 13 bits")]
        Self::MultiRange {
            count: count as u8,
            ranges,
        }
    }
}

#[inline]
pub(crate) fn eval_op(op: PredicateOp, v: Simd<u8, 64>) -> Mask<i8, 64> {
    match op {
        PredicateOp::Exact(c) => v.simd_eq(Simd::splat(c)),
        PredicateOp::AtMost(hi) => v.simd_le(Simd::splat(hi)),
        PredicateOp::AtLeast(lo) => v.simd_ge(Simd::splat(lo)),
        PredicateOp::Range { lo, len } => (v - Simd::splat(lo)).simd_le(Simd::splat(len)),
        PredicateOp::NotExact(c) => v.simd_ne(Simd::splat(c)),
        PredicateOp::MultiRange { count, ranges } => {
            let mut acc = Mask::splat(false);
            for (lo, len) in ranges.into_iter().take(usize::from(count)) {
                acc |= (v - Simd::splat(lo)).simd_le(Simd::splat(len));
            }
            acc
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_all_8192_predicates_lower_identically() {
        let mut values = [0u8; 64];
        for (idx, slot) in values.iter_mut().take(13).enumerate() {
            *slot = u8::try_from(idx).unwrap();
        }
        let v = Simd::from_array(values);

        for mask in 0u16..(1 << 13) {
            let pred = CellPredicate(mask);
            let op = PredicateOp::from_predicate(pred);
            let result = eval_op(op, v).to_bitmask();

            for raw in 0u8..=12 {
                let expected = pred.matches_raw(raw);
                let actual = ((result >> raw) & 1) != 0;
                assert_eq!(actual, expected, "mismatch for mask {mask:#06x} ({op:?}) at raw {raw}");
            }
        }
    }
}
