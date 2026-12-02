//! 16-bit single-cell predicates and 3-byte SIMD interval-lowering operations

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

/// Compact 3-byte lowered SIMD comparison operation for a [`CellPredicate`]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PredicateOp {
    /// Matches no cell states
    Never,
    /// Single equality check (`v == c`)
    Exact(u8),
    /// Upper-bounded check (`v <= upper`)
    AtMost(u8),
    /// Lower-bounded check (`v >= lower`)
    AtLeast(u8),
    /// Single inequality check (`v != c`)
    NotExact(u8),
    /// Contiguous range check (`(v - lower) <= length`)
    Range {
        /// Inclusive lower bound
        lower: u8,
        /// Interval length (`upper - lower`)
        length: u8,
    },
    /// Complemented contiguous range check (`!((v - lower) <= length)`)
    NotRange {
        /// Inclusive excluded lower bound
        lower: u8,
        /// Excluded interval length (`upper - lower`)
        length: u8,
    },
    /// Union of bit runs packed into low (`0..=7`) and high (`8..=12`) bytes
    Bitmask {
        /// States `0..=7`
        low: u8,
        /// States `8..=12`
        high: u8,
    },
    /// Complemented union of bit runs over `0..=12`
    NotBitmask {
        /// Excluded states `0..=7`
        low: u8,
        /// Excluded states `8..=12`
        high: u8,
    },
}

const fn single_run_bounds(mask: u16) -> Option<(u8, u8)> {
    if mask == 0 {
        return None;
    }
    #[allow(clippy::cast_possible_truncation, reason = "trailing_zeros on 13-bit mask <= 12")]
    let lower = mask.trailing_zeros() as u8;
    let shifted = mask >> lower;
    #[allow(clippy::cast_possible_truncation, reason = "trailing_ones on 13-bit mask <= 13")]
    let run_len = shifted.trailing_ones() as u8;
    if (shifted >> run_len) == 0 {
        Some((lower, run_len - 1))
    } else {
        None
    }
}

const fn count_runs(mut mask: u16) -> u8 {
    let mut runs = 0u8;
    while mask != 0 {
        let start = mask.trailing_zeros();
        let shifted = mask >> start;
        let run_len = shifted.trailing_ones();
        #[allow(clippy::cast_possible_truncation, reason = "clear mask fits in 16 bits")]
        let clear = (((1u32 << run_len) - 1) << start) as u16;
        mask &= !clear;
        runs += 1;
    }
    runs
}

impl PredicateOp {
    /// Lowers a [`CellPredicate`] into a minimal 3-byte [`PredicateOp`]
    #[must_use]
    pub const fn from_predicate(predicate: CellPredicate) -> Self {
        let mask = predicate.bits() & CellPredicate::ANY.bits();
        if mask == 0 {
            return Self::Never;
        }

        if let Some((lower, length)) = single_run_bounds(mask) {
            let upper = lower + length;
            if length == 0 {
                return Self::Exact(lower);
            }
            if lower == 0 {
                return Self::AtMost(upper);
            }
            if upper == MAX_STATE {
                return Self::AtLeast(lower);
            }
            return Self::Range { lower, length };
        }

        let complement = CellPredicate::ANY.bits() & !mask;
        if let Some((lower, length)) = single_run_bounds(complement) {
            if length == 0 {
                return Self::NotExact(lower);
            }
            return Self::NotRange { lower, length };
        }

        if count_runs(mask) <= count_runs(complement) {
            #[allow(clippy::cast_possible_truncation, reason = "mask split into low and high bytes")]
            Self::Bitmask {
                low: (mask & 0xFF) as u8,
                high: (mask >> 8) as u8,
            }
        } else {
            #[allow(
                clippy::cast_possible_truncation,
                reason = "complement split into low and high bytes"
            )]
            Self::NotBitmask {
                low: (complement & 0xFF) as u8,
                high: (complement >> 8) as u8,
            }
        }
    }
}

#[inline]
fn eval_bitmask(bits: u16, vector: Simd<u8, 64>) -> Mask<i8, 64> {
    let table = std::array::from_fn::<u8, 16, _>(|state| {
        if state <= usize::from(MAX_STATE) && ((bits >> state) & 1) != 0 {
            0xFF
        } else {
            0
        }
    });
    let lut = Simd::<u8, 16>::from_array(table);
    let lanes = vector.to_array();
    let mut out = [0u8; 64];
    for chunk in 0..4 {
        let base = chunk * 16;
        let indices = Simd::<u8, 16>::from_slice(&lanes[base..base + 16]);
        out[base..base + 16].copy_from_slice(&lut.swizzle_dyn(indices).to_array());
    }
    Simd::<u8, 64>::from_array(out).simd_ne(Simd::splat(0))
}

#[inline]
pub(crate) fn eval_op(op: PredicateOp, vector: Simd<u8, 64>) -> Mask<i8, 64> {
    match op {
        PredicateOp::Never => Mask::splat(false),
        PredicateOp::Exact(value) => vector.simd_eq(Simd::splat(value)),
        PredicateOp::AtMost(upper) => vector.simd_le(Simd::splat(upper)),
        PredicateOp::AtLeast(lower) => vector.simd_ge(Simd::splat(lower)),
        PredicateOp::NotExact(value) => vector.simd_ne(Simd::splat(value)),
        PredicateOp::Range { lower, length } => (vector - Simd::splat(lower)).simd_le(Simd::splat(length)),
        PredicateOp::NotRange { lower, length } => !(vector - Simd::splat(lower)).simd_le(Simd::splat(length)),
        PredicateOp::Bitmask { low, high } => eval_bitmask(u16::from(low) | (u16::from(high) << 8), vector),
        PredicateOp::NotBitmask { low, high } => !eval_bitmask(u16::from(low) | (u16::from(high) << 8), vector),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const _: () = assert!(size_of::<PredicateOp>() == 3);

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
