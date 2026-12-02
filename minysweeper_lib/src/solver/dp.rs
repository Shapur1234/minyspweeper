//! Normalized prefix/suffix DP convolution and global log-space mine-count weighting

use std::collections::BTreeMap;

use crate::{
    board::Coord,
    solver::{error::SolverError, exact::ExactComponentResult, probability::CellProbability},
};

pub(crate) const PROB_EPSILON: f64 = 1e-15;

struct BoundedDist {
    min_m: usize,
    max_m: usize,
    values: Vec<f64>,
}

impl BoundedDist {
    fn identity() -> Self {
        Self {
            min_m: 0,
            max_m: 0,
            values: vec![1.0],
        }
    }

    fn get(&self, mines: usize) -> f64 {
        if mines < self.min_m || mines > self.max_m {
            0.0
        } else {
            self.values[mines - self.min_m]
        }
    }
}

pub(crate) fn combine_exact_global(
    var_coords: &[Coord],
    components: &[ExactComponentResult],
    effective_remaining_mines: usize,
    outside_count: usize,
    mut result_map: BTreeMap<Coord, CellProbability>,
) -> Result<crate::solver::probability::ProbabilityMap, SolverError> {
    if let [single] = components {
        return combine_single_exact_component(
            var_coords,
            single,
            effective_remaining_mines,
            outside_count,
            result_map,
        );
    }

    let comp_count = components.len();
    let max_m = effective_remaining_mines;

    let mut prefix = Vec::with_capacity(comp_count + 1);
    prefix.push(BoundedDist::identity());
    for comp in components {
        let next = convolve_capped(prefix.last().expect("non-empty"), comp, max_m).ok_or(SolverError::Contradiction)?;
        prefix.push(next);
    }

    let mut suffix: Vec<Option<BoundedDist>> = (0..=comp_count).map(|_| None).collect();
    suffix[comp_count] = Some(BoundedDist::identity());
    for idx in (0..comp_count).rev() {
        let next = convolve_capped(suffix[idx + 1].as_ref().expect("populated"), &components[idx], max_m)
            .ok_or(SolverError::Contradiction)?;
        suffix[idx] = Some(next);
    }

    let dp_total = &prefix[comp_count];
    let mut ln_weights = vec![f64::NEG_INFINITY; max_m + 1];
    let mut any_valid = false;
    for (offset, (&total_way, ln_slot)) in dp_total
        .values
        .iter()
        .zip(ln_weights[dp_total.min_m..=dp_total.max_m].iter_mut())
        .enumerate()
    {
        let m = dp_total.min_m + offset;
        let r = max_m - m;
        if total_way > 0.0 && r <= outside_count {
            *ln_slot = ln_binomial(outside_count, r);
            any_valid = true;
        }
    }

    if !any_valid {
        return Err(SolverError::Contradiction);
    }

    for (idx, comp) in components.iter().enumerate() {
        combine_component_log_space(
            var_coords,
            comp,
            &prefix[idx],
            suffix[idx + 1].as_ref().expect("populated"),
            &ln_weights,
            max_m,
            &mut result_map,
        )?;
    }

    let outside = compute_exact_outside_probability(dp_total, &ln_weights, max_m, outside_count)?;

    Ok(crate::solver::probability::ProbabilityMap {
        frontier: result_map,
        outside,
    })
}

fn combine_single_exact_component(
    var_coords: &[Coord],
    comp: &ExactComponentResult,
    max_m: usize,
    outside_count: usize,
    mut result_map: BTreeMap<Coord, CellProbability>,
) -> Result<crate::solver::probability::ProbabilityMap, SolverError> {
    let mut joint_log = vec![f64::NEG_INFINITY; comp.stride];
    let mut max_joint = f64::NEG_INFINITY;
    let mut has_outside_mine = false;
    let mut has_outside_safe = false;

    for (k_offset, &way_k) in comp.ways.iter().enumerate() {
        let k = comp.min_k + k_offset;
        if k > max_m || way_k <= 0.0 {
            continue;
        }
        let r = max_m - k;
        if r > outside_count {
            continue;
        }
        let jl = way_k.ln() + ln_binomial(outside_count, r);
        joint_log[k_offset] = jl;
        max_joint = max_joint.max(jl);
        if r > 0 {
            has_outside_mine = true;
        }
        if r < outside_count {
            has_outside_safe = true;
        }
    }

    if !max_joint.is_finite() {
        return Err(SolverError::Contradiction);
    }

    let norm_weights: Vec<f64> = joint_log
        .iter()
        .map(|&jl| if jl.is_finite() { (jl - max_joint).exp() } else { 0.0 })
        .collect();

    emit_component_probabilities(var_coords, comp, &joint_log, &norm_weights, &mut result_map);

    let outside = if outside_count == 0 {
        None
    } else if !has_outside_mine {
        Some(CellProbability::Exact(0.0))
    } else if !has_outside_safe {
        Some(CellProbability::Exact(1.0))
    } else {
        let mut mine_mass = 0.0;
        let mut safe_mass = 0.0;
        for (k_offset, &w) in norm_weights.iter().enumerate() {
            if w <= 0.0 {
                continue;
            }
            let r = max_m - (comp.min_k + k_offset);
            #[allow(
                clippy::cast_precision_loss,
                reason = "r and outside_count <= 2500 fit exactly in f64"
            )]
            {
                mine_mass += w * (r as f64);
                safe_mass += w * ((outside_count - r) as f64);
            }
        }
        Some(CellProbability::Exact(
            (mine_mass / (mine_mass + safe_mass)).clamp(PROB_EPSILON, 1.0 - PROB_EPSILON),
        ))
    };

    Ok(crate::solver::probability::ProbabilityMap {
        frontier: result_map,
        outside,
    })
}

fn combine_component_log_space(
    var_coords: &[Coord],
    comp: &ExactComponentResult,
    prefix_dist: &BoundedDist,
    suffix_dist: &BoundedDist,
    ln_weights: &[f64],
    max_m: usize,
    result_map: &mut BTreeMap<Coord, CellProbability>,
) -> Result<(), SolverError> {
    let excl = combine_prefix_suffix(prefix_dist, suffix_dist, max_m).ok_or(SolverError::Contradiction)?;
    let mut log_comp_weight = vec![f64::NEG_INFINITY; comp.stride];

    for (k_offset, slot) in log_comp_weight.iter_mut().enumerate() {
        let k = comp.min_k + k_offset;
        if k > max_m || comp.ways[k_offset] <= 0.0 {
            continue;
        }
        let m_rest_hi = excl.max_m.min(max_m - k);
        if excl.min_m > m_rest_hi {
            continue;
        }
        let mut max_term = f64::NEG_INFINITY;
        for m_rest in excl.min_m..=m_rest_hi {
            let rest_ways = excl.get(m_rest);
            let ln_out = ln_weights[k + m_rest];
            if rest_ways > 0.0 && ln_out.is_finite() {
                max_term = max_term.max(rest_ways.ln() + ln_out);
            }
        }
        if max_term.is_finite() {
            let mut sum_exp = 0.0f64;
            for m_rest in excl.min_m..=m_rest_hi {
                let rest_ways = excl.get(m_rest);
                let ln_out = ln_weights[k + m_rest];
                if rest_ways > 0.0 && ln_out.is_finite() {
                    sum_exp += ((rest_ways.ln() + ln_out) - max_term).exp();
                }
            }
            *slot = max_term + sum_exp.ln();
        }
    }

    let mut max_joint = f64::NEG_INFINITY;
    let mut joint_log = vec![f64::NEG_INFINITY; comp.stride];
    for k_offset in 0..comp.stride {
        if log_comp_weight[k_offset].is_finite() {
            let jl = comp.ways[k_offset].ln() + log_comp_weight[k_offset];
            joint_log[k_offset] = jl;
            max_joint = max_joint.max(jl);
        }
    }

    if !max_joint.is_finite() {
        return Err(SolverError::Contradiction);
    }

    let norm_weights: Vec<f64> = joint_log
        .iter()
        .map(|&jl| if jl.is_finite() { (jl - max_joint).exp() } else { 0.0 })
        .collect();

    emit_component_probabilities(var_coords, comp, &joint_log, &norm_weights, result_map);
    Ok(())
}

fn emit_component_probabilities(
    var_coords: &[Coord],
    comp: &ExactComponentResult,
    joint_log: &[f64],
    norm_weights: &[f64],
    result_map: &mut BTreeMap<Coord, CellProbability>,
) {
    for (local_idx, &global_var) in comp.global_vars.iter().enumerate() {
        let base = local_idx * comp.stride;
        let mut has_any_mine = false;
        let mut has_any_safe = false;
        let mut mine_weight = 0.0;
        let mut safe_weight = 0.0;

        for (k_offset, &w) in norm_weights.iter().enumerate() {
            if !joint_log[k_offset].is_finite() {
                continue;
            }
            let total_k = comp.ways[k_offset];
            let mine_k = comp.mine_ways[base + k_offset];
            if mine_k > 0.0 {
                has_any_mine = true;
            }
            if mine_k < total_k {
                has_any_safe = true;
            }
            if w > 0.0 {
                let frac_mine = mine_k / total_k;
                mine_weight += w * frac_mine;
                safe_weight += w * (1.0 - frac_mine);
            }
        }

        let prob = if !has_any_mine {
            0.0
        } else if !has_any_safe {
            1.0
        } else {
            (mine_weight / (mine_weight + safe_weight)).clamp(PROB_EPSILON, 1.0 - PROB_EPSILON)
        };
        result_map.insert(var_coords[usize::from(global_var)], CellProbability::Exact(prob));
    }
}

fn compute_exact_outside_probability(
    dp_total: &BoundedDist,
    ln_weights: &[f64],
    max_m: usize,
    outside_count: usize,
) -> Result<Option<CellProbability>, SolverError> {
    if outside_count == 0 {
        return Ok(None);
    }

    let mut max_log_w = f64::NEG_INFINITY;
    let mut has_outside_mine = false;
    let mut has_outside_safe = false;
    for (offset, (&ways_m, &ln_out)) in dp_total
        .values
        .iter()
        .zip(ln_weights[dp_total.min_m..=dp_total.max_m].iter())
        .enumerate()
    {
        let m = dp_total.min_m + offset;
        if ways_m > 0.0 && ln_out.is_finite() {
            max_log_w = max_log_w.max(ways_m.ln() + ln_out);
            let r = max_m - m;
            if r > 0 {
                has_outside_mine = true;
            }
            if r < outside_count {
                has_outside_safe = true;
            }
        }
    }

    if !max_log_w.is_finite() {
        return Err(SolverError::Contradiction);
    }

    let outside_prob = if !has_outside_mine {
        0.0
    } else if !has_outside_safe {
        1.0
    } else {
        let mut mine_mass = 0.0;
        let mut safe_mass = 0.0;
        for (offset, (&ways_m, &ln_out)) in dp_total
            .values
            .iter()
            .zip(ln_weights[dp_total.min_m..=dp_total.max_m].iter())
            .enumerate()
        {
            if ways_m <= 0.0 || !ln_out.is_finite() {
                continue;
            }
            let m = dp_total.min_m + offset;
            let w = ((ways_m.ln() + ln_out) - max_log_w).exp();
            let r = max_m - m;
            #[allow(
                clippy::cast_precision_loss,
                reason = "r and outside_count <= 2500 fit exactly in f64"
            )]
            {
                mine_mass += w * (r as f64);
                safe_mass += w * ((outside_count - r) as f64);
            }
        }
        (mine_mass / (mine_mass + safe_mass)).clamp(PROB_EPSILON, 1.0 - PROB_EPSILON)
    };
    Ok(Some(CellProbability::Exact(outside_prob)))
}

fn convolve_capped(dist: &BoundedDist, comp: &ExactComponentResult, cap_m: usize) -> Option<BoundedDist> {
    convolve_slices(dist.min_m, &dist.values, comp.min_k, &comp.ways, cap_m)
}

fn combine_prefix_suffix(prefix: &BoundedDist, suffix: &BoundedDist, cap_m: usize) -> Option<BoundedDist> {
    convolve_slices(prefix.min_m, &prefix.values, suffix.min_m, &suffix.values, cap_m)
}

fn convolve_slices(
    left_min: usize,
    left: &[f64],
    right_min: usize,
    right: &[f64],
    cap_m: usize,
) -> Option<BoundedDist> {
    let out_min = left_min + right_min;
    if out_min > cap_m {
        return None;
    }
    let left_max = left_min + left.len() - 1;
    let right_max = right_min + right.len() - 1;
    let out_max = (left_max + right_max).min(cap_m);
    let mut out = vec![0.0; out_max - out_min + 1];

    for (left_off, &left_val) in left.iter().enumerate() {
        if left_val == 0.0 {
            continue;
        }
        let m_left = left_min + left_off;
        if m_left + right_min > cap_m {
            break;
        }
        let r_limit = (cap_m - m_left - right_min).min(right.len() - 1);
        for (right_off, &right_val) in right[..=r_limit].iter().enumerate() {
            if right_val > 0.0 {
                out[(m_left + right_min + right_off) - out_min] += left_val * right_val;
            }
        }
    }

    tighten_and_normalize(out_min, out)
}

fn tighten_and_normalize(base_m: usize, mut values: Vec<f64>) -> Option<BoundedDist> {
    let first = values.iter().position(|&v| v > 0.0)?;
    let last = values.iter().rposition(|&v| v > 0.0).unwrap_or(first);
    values.drain(..first);
    values.truncate(last - first + 1);
    let peak = values.iter().copied().fold(0.0f64, f64::max);
    if peak > 0.0 {
        for v in &mut values {
            *v /= peak;
        }
    }
    Some(BoundedDist {
        min_m: base_m + first,
        max_m: base_m + last,
        values,
    })
}

fn ln_binomial(n: usize, k: usize) -> f64 {
    let k = k.min(n - k);
    let mut sum = 0.0f64;
    for i in 1..=k {
        #[allow(clippy::cast_precision_loss, reason = "n, k <= 2500 fit exactly in f64")]
        {
            sum += ((n - i + 1) as f64).ln() - (i as f64).ln();
        }
    }
    sum
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_dp_convolution_bounds_cap_and_contradiction() {
        let id = BoundedDist::identity();
        let comp = ExactComponentResult {
            global_vars: vec![0, 1],
            min_k: 1,
            ways: vec![2.0, 4.0],
            mine_ways: vec![1.0, 2.0, 1.0, 2.0],
            stride: 2,
        };

        assert!(convolve_capped(&id, &comp, 0).is_none());

        let capped = convolve_capped(&id, &comp, 1).expect("k = 1 fits in cap 1");
        assert_eq!(capped.min_m, 1);
        assert_eq!(capped.max_m, 1);
        assert_eq!(capped.values, vec![1.0]);

        let full = convolve_capped(&id, &comp, 5).expect("full range");
        assert_eq!(full.min_m, 1);
        assert_eq!(full.max_m, 2);
        assert_eq!(full.values, vec![0.5, 1.0]);
    }

    #[test]
    fn test_ln_binomial_symmetry_and_edges() {
        assert!((ln_binomial(10, 0) - 0.0).abs() < 1e-12);
        assert!((ln_binomial(10, 10) - 0.0).abs() < 1e-12);
        assert!((ln_binomial(12, 4) - ln_binomial(12, 8)).abs() < 1e-12);
        assert!((ln_binomial(10, 3) - 120.0f64.ln()).abs() < 1e-12);
    }
}
