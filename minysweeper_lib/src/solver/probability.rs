//! Probability solver orchestration and bounded SAT sampling fallback

use std::collections::BTreeMap;

use varisat::ExtendFormula;

use crate::{
    board::{Board, Coord},
    solver::{
        dp::{PROB_EPSILON, combine_exact_global},
        error::SolverError,
        exact::{ExactComponentResult, count_component_exact},
        frontier::{ConnectedComponent, Constraint, dedup_constraints, extract_frontier, split_components},
        sat::{ForcedState, build_component_solver, find_forced_variables},
    },
};

const MAX_EXACT_NODES: usize = 50_000;
const MAX_SAMPLE_MODELS: usize = 48;

/// Mine probability for a single tile, distinguishing exact deductions from approximations
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
pub enum CellProbability {
    /// Exact probability from complete enumeration or SAT proof (`0.0` and `1.0` are guaranteed)
    Exact(f64),
    /// Approximate probability from bounded SAT sampling (`strictly in 0.01..=0.99`)
    Approximate(f64),
}

impl CellProbability {
    /// Returns the numeric probability in `0.0..=1.0`
    #[must_use]
    pub const fn value(self) -> f64 {
        match self {
            Self::Exact(value) | Self::Approximate(value) => value,
        }
    }

    /// Returns `true` if the probability was computed exactly
    #[must_use]
    pub const fn is_exact(self) -> bool {
        matches!(self, Self::Exact(_))
    }

    /// Returns `true` only when the cell is proven 100% safe
    #[must_use]
    pub fn is_certain_safe(self) -> bool {
        matches!(self, Self::Exact(value) if value == 0.0)
    }

    /// Returns `true` only when the cell is proven 100% mined
    #[must_use]
    #[allow(clippy::float_cmp, reason = "Exact(1.0) is emitted verbatim without rounding")]
    pub fn is_certain_mine(self) -> bool {
        matches!(self, Self::Exact(value) if value == 1.0)
    }
}

/// Complete mine probability report for the frontier and any unconstrained outside tiles
#[derive(Debug, Clone, PartialEq)]
pub struct ProbabilityMap {
    /// Mine probability for each clickable tile adjacent to at least one revealed clue
    pub frontier: BTreeMap<Coord, CellProbability>,
    /// Shared probability for every clickable tile not adjacent to any revealed clue
    pub outside: Option<CellProbability>,
}

pub(crate) enum SubComponentResult {
    Exact(ExactComponentResult),
    Approximate { vars: Vec<(u16, f64)> },
}

/// Computes frontier and outside-tile mine probabilities using exact component counting and global DP,
/// falling back to `varisat` backbone extraction and bounded SAT sampling only for oversized components
///
/// # Errors
///
/// Returns [`SolverError::Contradiction`] when the board's revealed clues and flags are unsatisfiable
pub fn solve_probabilities(board: &Board) -> Result<ProbabilityMap, SolverError> {
    let frontier = extract_frontier(board)?;
    let outside_count = frontier.outside_count;

    if frontier.var_coords.is_empty() {
        return empty_frontier_probabilities(frontier.remaining_mines, outside_count);
    }

    let mut effective_remaining_mines = frontier.remaining_mines;
    let initial_components = split_components(frontier.var_coords.len(), &frontier.constraints);
    let mut local_map = vec![u16::MAX; frontier.var_coords.len()];
    let mut result_map = BTreeMap::new();
    let mut solved_subs = Vec::with_capacity(initial_components.len());
    let mut any_approximate = false;

    for component in &initial_components {
        if let Some(exact) = count_component_exact(
            component,
            &frontier.constraints,
            effective_remaining_mines,
            MAX_EXACT_NODES,
            &mut local_map,
        )? {
            solved_subs.push(SubComponentResult::Exact(exact));
            continue;
        }

        // Exact counting exceeded node budget: run varisat backbone on this component,
        // strip forced cells, and retry exact counting on any resulting sub-components
        let forced = find_forced_variables(component, &frontier.constraints, &mut local_map)?;
        let mut forced_state = vec![None; frontier.var_coords.len()];
        for (global_var, state) in forced {
            forced_state[usize::from(global_var)] = Some(state);
            match state {
                ForcedState::Mine => {
                    effective_remaining_mines = effective_remaining_mines
                        .checked_sub(1)
                        .ok_or(SolverError::Contradiction)?;
                    result_map.insert(
                        frontier.var_coords[usize::from(global_var)],
                        CellProbability::Exact(1.0),
                    );
                }
                ForcedState::Safe => {
                    result_map.insert(
                        frontier.var_coords[usize::from(global_var)],
                        CellProbability::Exact(0.0),
                    );
                }
            }
        }

        let component_constraints: Vec<Constraint> = component
            .constraints
            .iter()
            .map(|&idx| frontier.constraints[idx])
            .collect();
        let mut reduced = strip_forced_from_constraints(&component_constraints, &forced_state)?;
        dedup_constraints(&mut reduced)?;
        let sub_components = split_components(frontier.var_coords.len(), &reduced);

        for sub in &sub_components {
            if let Some(exact) = count_component_exact(
                sub,
                &reduced,
                effective_remaining_mines,
                MAX_EXACT_NODES,
                &mut local_map,
            )? {
                solved_subs.push(SubComponentResult::Exact(exact));
            } else {
                any_approximate = true;
                let approx = sample_component_sat(sub, &reduced, &mut local_map)?;
                solved_subs.push(SubComponentResult::Approximate { vars: approx });
            }
        }
    }

    if solved_subs.is_empty() {
        let outside = compute_uniform_outside(effective_remaining_mines, outside_count)?;
        return Ok(ProbabilityMap {
            frontier: result_map,
            outside,
        });
    }

    if !any_approximate {
        let exact_subs: Vec<ExactComponentResult> = solved_subs
            .into_iter()
            .filter_map(|sub| match sub {
                SubComponentResult::Exact(exact) => Some(exact),
                SubComponentResult::Approximate { .. } => None,
            })
            .collect();
        return combine_exact_global(
            &frontier.var_coords,
            &exact_subs,
            effective_remaining_mines,
            outside_count,
            result_map,
        );
    }

    combine_approximate_fallback(
        &frontier.var_coords,
        solved_subs,
        effective_remaining_mines,
        outside_count,
        result_map,
    )
}

pub(crate) fn combine_approximate_fallback(
    var_coords: &[Coord],
    solved_subs: Vec<SubComponentResult>,
    effective_remaining_mines: usize,
    outside_count: usize,
    mut result_map: BTreeMap<Coord, CellProbability>,
) -> Result<ProbabilityMap, SolverError> {
    let min_exact_mines: usize = solved_subs
        .iter()
        .filter_map(|sub| match sub {
            SubComponentResult::Exact(exact) => Some(exact.min_k),
            SubComponentResult::Approximate { .. } => None,
        })
        .sum();
    if min_exact_mines > effective_remaining_mines {
        return Err(SolverError::Contradiction);
    }

    let mut expected_frontier_mines = 0.0f64;
    for sub in solved_subs {
        match sub {
            SubComponentResult::Exact(exact) if exact.stride == 1 => {
                let total_local = exact.ways[0];
                if total_local <= 0.0 {
                    return Err(SolverError::Contradiction);
                }
                expected_frontier_mines += f64::from(u32::try_from(exact.min_k).unwrap_or(u32::MAX));
                for (local_idx, &global_var) in exact.global_vars.iter().enumerate() {
                    let mine_val = exact.mine_ways[local_idx];
                    let prob = if mine_val <= 0.0 {
                        0.0
                    } else if mine_val >= total_local {
                        1.0
                    } else {
                        (mine_val / total_local).clamp(PROB_EPSILON, 1.0 - PROB_EPSILON)
                    };
                    result_map.insert(var_coords[usize::from(global_var)], CellProbability::Exact(prob));
                }
            }
            SubComponentResult::Exact(exact) => {
                let total_local: f64 = exact.ways.iter().sum();
                if total_local <= 0.0 {
                    return Err(SolverError::Contradiction);
                }
                for (k_offset, &way_count) in exact.ways.iter().enumerate() {
                    let k = exact.min_k + k_offset;
                    expected_frontier_mines +=
                        (way_count / total_local) * f64::from(u32::try_from(k).unwrap_or(u32::MAX));
                }
                for (local_idx, &global_var) in exact.global_vars.iter().enumerate() {
                    let base = local_idx * exact.stride;
                    let mine_sum: f64 = exact.mine_ways[base..base + exact.stride].iter().sum();
                    let cell_prob = if mine_sum <= 0.0 {
                        CellProbability::Exact(0.0)
                    } else if mine_sum >= total_local {
                        CellProbability::Exact(1.0)
                    } else {
                        CellProbability::Approximate((mine_sum / total_local).clamp(0.01, 0.99))
                    };
                    result_map.insert(var_coords[usize::from(global_var)], cell_prob);
                }
            }
            SubComponentResult::Approximate { vars } => {
                for (global_var, prob) in vars {
                    expected_frontier_mines += prob;
                    result_map.insert(var_coords[usize::from(global_var)], CellProbability::Approximate(prob));
                }
            }
        }
    }

    let outside = if outside_count == 0 {
        None
    } else if effective_remaining_mines == 0 {
        Some(CellProbability::Exact(0.0))
    } else {
        #[allow(clippy::cast_precision_loss, reason = "remaining mines <= 2500 fits exactly in f64")]
        let rem = effective_remaining_mines as f64;
        #[allow(clippy::cast_precision_loss, reason = "outside count <= 2500 fits exactly in f64")]
        let out_total = outside_count as f64;
        let est = ((rem - expected_frontier_mines) / out_total).clamp(0.01, 0.99);
        Some(CellProbability::Approximate(est))
    };

    Ok(ProbabilityMap {
        frontier: result_map,
        outside,
    })
}

fn empty_frontier_probabilities(remaining_mines: usize, outside_count: usize) -> Result<ProbabilityMap, SolverError> {
    let outside = compute_uniform_outside(remaining_mines, outside_count)?;
    Ok(ProbabilityMap {
        frontier: BTreeMap::new(),
        outside,
    })
}

fn compute_uniform_outside(
    remaining_mines: usize,
    outside_count: usize,
) -> Result<Option<CellProbability>, SolverError> {
    if remaining_mines > outside_count {
        return Err(SolverError::Contradiction);
    }
    if outside_count == 0 {
        return Ok(None);
    }
    #[allow(
        clippy::cast_precision_loss,
        reason = "mine and tile counts <= 2500 fit exactly in f64"
    )]
    let prob = (remaining_mines as f64) / (outside_count as f64);
    Ok(Some(CellProbability::Exact(prob.clamp(0.0, 1.0))))
}

fn strip_forced_from_constraints(
    constraints: &[Constraint],
    forced_state: &[Option<ForcedState>],
) -> Result<Vec<Constraint>, SolverError> {
    let mut reduced = Vec::new();
    for constraint in constraints {
        let mut vars = [0u16; 8];
        let mut var_len = 0usize;
        let mut forced_mines = 0u8;

        for &global_var in constraint.var_slice() {
            match forced_state[usize::from(global_var)] {
                Some(ForcedState::Mine) => forced_mines += 1,
                Some(ForcedState::Safe) => {}
                None => {
                    vars[var_len] = global_var;
                    var_len += 1;
                }
            }
        }

        let Some(target) = constraint.target.checked_sub(forced_mines) else {
            return Err(SolverError::Contradiction);
        };
        if usize::from(target) > var_len {
            return Err(SolverError::Contradiction);
        }
        if var_len > 0 {
            reduced.push(Constraint {
                vars,
                len: u8::try_from(var_len).expect("at most 8 neighbors"),
                target,
            });
        }
    }
    Ok(reduced)
}

fn sample_component_sat(
    component: &ConnectedComponent,
    constraints: &[Constraint],
    local_map: &mut [u16],
) -> Result<Vec<(u16, f64)>, SolverError> {
    let var_count = component.vars.len();
    let mut solver = build_component_solver(component, constraints, local_map)?;
    let mut mine_hits = vec![0usize; var_count];
    let mut total_models = 0usize;

    for sample_idx in 0..MAX_SAMPLE_MODELS {
        let probe_var = varisat::Var::from_index((sample_idx / 2) % var_count);
        let probe_lit = varisat::Lit::from_var(probe_var, sample_idx.is_multiple_of(2));
        solver.assume(&[probe_lit]);
        let found = if matches!(solver.solve(), Ok(true)) {
            true
        } else {
            solver.assume(&[]);
            matches!(solver.solve(), Ok(true))
        };
        if !found {
            break;
        }
        let Some(model) = solver.model() else {
            break;
        };
        total_models += 1;

        let mut blocking_clause = Vec::with_capacity(var_count);
        for lit in model {
            let idx = lit.var().index();
            if idx < var_count {
                if lit.is_positive() {
                    mine_hits[idx] += 1;
                }
                blocking_clause.push(!lit);
            }
        }
        solver.assume(&[]);
        solver.add_clause(&blocking_clause);
    }

    if total_models == 0 {
        return Err(SolverError::Contradiction);
    }

    #[allow(clippy::cast_precision_loss, reason = "sample count <= 48")]
    let denom = total_models as f64;
    Ok(component
        .vars
        .iter()
        .enumerate()
        .map(|(idx, &global_var)| {
            #[allow(clippy::cast_precision_loss, reason = "hit count <= 48")]
            let raw = (mine_hits[idx] as f64) / denom;
            (global_var, raw.clamp(0.01, 0.99))
        })
        .collect())
}
