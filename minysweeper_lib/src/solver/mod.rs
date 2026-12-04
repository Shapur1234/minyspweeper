//! Mine probability solver backed by the `varisat` CDCL SAT solver

use std::collections::{BTreeMap, VecDeque};

use varisat::{ExtendFormula, Lit, Solver, Var};

use crate::{
    board::{Board, CellAction, CellMark, Coord, GameStatus, PlayerCell, StepOutcome},
    pattern::BuiltinRule,
};

const MAX_MODELS_PER_COMPONENT: usize = 256;

#[derive(Debug, Clone)]
struct Constraint {
    vars: Vec<usize>,
    target: usize,
}

/// Computes the probability (`0.0..=1.0`) of being a mine for each bordering hidden tile using `varisat`
#[must_use]
pub fn solve_border_probabilities(board: &Board) -> BTreeMap<Coord, f64> {
    let (var_coords, constraints) = extract_frontier(board);
    if var_coords.is_empty() {
        return BTreeMap::new();
    }

    let mut var_to_constraints = vec![Vec::new(); var_coords.len()];
    for (c_idx, constraint) in constraints.iter().enumerate() {
        for &v_idx in &constraint.vars {
            var_to_constraints[v_idx].push(c_idx);
        }
    }

    let mut visited_vars = vec![false; var_coords.len()];
    let mut visited_constraints = vec![false; constraints.len()];
    let mut probabilities = BTreeMap::new();

    for start_var in 0..var_coords.len() {
        if visited_vars[start_var] {
            continue;
        }

        let (comp_vars, comp_constraints) = collect_component(
            start_var,
            &constraints,
            &var_to_constraints,
            &mut visited_vars,
            &mut visited_constraints,
        );

        let Some(probs) = solve_component_sat(&comp_vars, &comp_constraints, &constraints) else {
            continue;
        };
        for (local_idx, &global_var) in comp_vars.iter().enumerate() {
            probabilities.insert(var_coords[global_var], probs[local_idx]);
        }
    }

    probabilities
}

fn deduce_certain_cells_sat(board: &Board) -> Vec<(Coord, bool)> {
    let (var_coords, constraints) = extract_frontier(board);
    if var_coords.is_empty() {
        return Vec::new();
    }

    let mut var_to_constraints = vec![Vec::new(); var_coords.len()];
    for (c_idx, constraint) in constraints.iter().enumerate() {
        for &v_idx in &constraint.vars {
            var_to_constraints[v_idx].push(c_idx);
        }
    }

    let mut visited_vars = vec![false; var_coords.len()];
    let mut visited_constraints = vec![false; constraints.len()];
    let mut out = Vec::new();

    for start_var in 0..var_coords.len() {
        if visited_vars[start_var] {
            continue;
        }
        let (comp_vars, comp_constraints) = collect_component(
            start_var,
            &constraints,
            &var_to_constraints,
            &mut visited_vars,
            &mut visited_constraints,
        );

        let mut local_map = BTreeMap::new();
        for (local_idx, &global_var) in comp_vars.iter().enumerate() {
            local_map.insert(global_var, local_idx);
        }

        let mut solver = Solver::new();
        let mut invalid = false;
        for &global_c in &comp_constraints {
            let constraint = &constraints[global_c];
            if constraint.target > constraint.vars.len() {
                invalid = true;
                break;
            }
            let local_vars: Vec<Var> = constraint
                .vars
                .iter()
                .map(|gv| Var::from_index(local_map[gv]))
                .collect();
            add_exact_cardinality_clauses(&mut solver, &local_vars, constraint.target);
        }
        if invalid {
            continue;
        }

        for (local_idx, &global_var) in comp_vars.iter().enumerate() {
            let var = Var::from_index(local_idx);
            solver.assume(&[Lit::from_var(var, true)]);
            let can_be_mine = matches!(solver.solve(), Ok(true));
            solver.assume(&[Lit::from_var(var, false)]);
            let can_be_safe = matches!(solver.solve(), Ok(true));

            match (can_be_mine, can_be_safe) {
                (true, false) => out.push((var_coords[global_var], true)),
                (false, true) => out.push((var_coords[global_var], false)),
                _ => {}
            }
        }
    }

    out
}

/// Simulates perfect logical play from `first_click` and returns `true` if `board` can be solved without guessing
#[must_use]
pub fn is_solvable_without_guessing(board: &Board, first_click: Coord) -> bool {
    let mut sim = board.clone();
    if sim.apply(first_click, CellAction::Reveal).is_err() {
        return false;
    }

    loop {
        loop {
            let changed = BuiltinRule::FloodFill.apply_once(&mut sim)
                + BuiltinRule::FlagClearMines.apply_once(&mut sim)
                + BuiltinRule::Chord.apply_once(&mut sim);
            if changed == 0 {
                break;
            }
        }

        match sim.status() {
            GameStatus::Won => return true,
            GameStatus::Lost { .. } => return false,
            GameStatus::Playing { flags_placed, .. } => {
                let deductions = deduce_certain_cells_sat(&sim);
                let mut deduced = 0usize;

                for (coord, is_mine) in deductions {
                    let action = if is_mine {
                        CellAction::SetMark(CellMark::Flagged)
                    } else {
                        CellAction::Reveal
                    };
                    if matches!(sim.apply(coord, action), Ok(StepOutcome::Updated { .. })) {
                        deduced += 1;
                    }
                }

                if deduced > 0 {
                    continue;
                }

                // Global mine count check: if all mines are flagged, every remaining hidden cell is safe
                if flags_placed == sim.mine_count() {
                    let remaining: Vec<Coord> = sim
                        .player_cells()
                        .filter_map(|(c, cell)| {
                            matches!(cell, PlayerCell::Unrevealed | PlayerCell::Question).then_some(c)
                        })
                        .collect();
                    for c in remaining {
                        let _ = sim.apply(c, CellAction::Reveal);
                    }
                    return matches!(sim.status(), GameStatus::Won);
                }

                return false;
            }
        }
    }
}

fn extract_frontier(board: &Board) -> (Vec<Coord>, Vec<Constraint>) {
    let mut var_coords = Vec::new();
    let mut var_index = BTreeMap::new();
    let mut constraints = Vec::new();

    for (coord, cell) in board.player_cells() {
        let PlayerCell::Revealed { adjacent_mines } = cell else {
            continue;
        };

        let mut vars = Vec::new();
        let mut flagged_count = 0usize;

        for neighbor in board.neighbors(coord) {
            match board.player_cell(neighbor) {
                Ok(PlayerCell::Flagged) => flagged_count += 1,
                Ok(PlayerCell::Unrevealed | PlayerCell::Question) => {
                    let idx = *var_index.entry(neighbor).or_insert_with(|| {
                        let next = var_coords.len();
                        var_coords.push(neighbor);
                        next
                    });
                    vars.push(idx);
                }
                _ => {}
            }
        }

        if !vars.is_empty() {
            let Some(target) = usize::from(adjacent_mines.into_inner()).checked_sub(flagged_count) else {
                // Overflagged neighbor: mark component unsatisfiable
                constraints.push(Constraint {
                    vars,
                    target: usize::MAX,
                });
                continue;
            };
            constraints.push(Constraint { vars, target });
        }
    }

    (var_coords, constraints)
}

fn collect_component(
    start_var: usize,
    constraints: &[Constraint],
    var_to_constraints: &[Vec<usize>],
    visited_vars: &mut [bool],
    visited_constraints: &mut [bool],
) -> (Vec<usize>, Vec<usize>) {
    let mut comp_vars = Vec::new();
    let mut comp_constraints = Vec::new();
    let mut queue = VecDeque::new();

    visited_vars[start_var] = true;
    queue.push_back(start_var);

    while let Some(v_idx) = queue.pop_front() {
        comp_vars.push(v_idx);
        for &c_idx in &var_to_constraints[v_idx] {
            if visited_constraints[c_idx] {
                continue;
            }
            visited_constraints[c_idx] = true;
            comp_constraints.push(c_idx);
            for &next_var in &constraints[c_idx].vars {
                if !visited_vars[next_var] {
                    visited_vars[next_var] = true;
                    queue.push_back(next_var);
                }
            }
        }
    }

    (comp_vars, comp_constraints)
}

#[allow(clippy::cast_precision_loss, reason = "probability ratio fits comfortably in f64")]
fn solve_component_sat(
    comp_vars: &[usize],
    comp_constraints: &[usize],
    all_constraints: &[Constraint],
) -> Option<Vec<f64>> {
    let var_count = comp_vars.len();
    let mut local_map = BTreeMap::new();
    for (local_idx, &global_var) in comp_vars.iter().enumerate() {
        local_map.insert(global_var, local_idx);
    }

    let mut solver = Solver::new();
    for &global_c in comp_constraints {
        let constraint = &all_constraints[global_c];
        if constraint.target > constraint.vars.len() {
            return None;
        }
        let local_vars: Vec<Var> = constraint
            .vars
            .iter()
            .map(|gv| Var::from_index(local_map[gv]))
            .collect();
        add_exact_cardinality_clauses(&mut solver, &local_vars, constraint.target);
    }

    let mut mine_hits = vec![0usize; var_count];
    let mut total_models = 0usize;

    while total_models < MAX_MODELS_PER_COMPONENT && matches!(solver.solve(), Ok(true)) {
        let model = solver.model()?;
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
        solver.add_clause(&blocking_clause);
    }

    if total_models == 0 {
        return None;
    }

    let total = total_models as f64;
    Some(mine_hits.into_iter().map(|hits| (hits as f64) / total).collect())
}

fn add_exact_cardinality_clauses(solver: &mut Solver<'_>, vars: &[Var], target: usize) {
    let n = vars.len();
    if target < n {
        for_each_combination(n, target + 1, &mut |indices| {
            let clause: Vec<Lit> = indices.iter().map(|&i| Lit::from_var(vars[i], false)).collect();
            solver.add_clause(&clause);
        });
    }

    if target > 0 {
        for_each_combination(n, n - target + 1, &mut |indices| {
            let clause: Vec<Lit> = indices.iter().map(|&i| Lit::from_var(vars[i], true)).collect();
            solver.add_clause(&clause);
        });
    }
}

fn for_each_combination(n: usize, k: usize, f: &mut impl FnMut(&[usize])) {
    fn recurse(start: usize, n: usize, k: usize, current: &mut Vec<usize>, f: &mut impl FnMut(&[usize])) {
        if current.len() == k {
            f(current);
            return;
        }
        let remaining_needed = k - current.len();
        for i in start..=(n - remaining_needed) {
            current.push(i);
            recurse(i + 1, n, k, current, f);
            current.pop();
        }
    }

    if k <= n {
        let mut current = Vec::with_capacity(k);
        recurse(0, n, k, &mut current, f);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::{BoardHeight, BoardWidth, CellAction, Dimensions, TrueCell};

    fn dims(width: u8, height: u8) -> Dimensions {
        Dimensions::builder()
            .width(BoardWidth::try_new(width).unwrap())
            .height(BoardHeight::try_new(height).unwrap())
            .build()
    }

    fn coord(x: u8, y: u8) -> Coord {
        Coord::builder()
            .x(crate::board::CoordX::try_new(x).unwrap())
            .y(crate::board::CoordY::try_new(y).unwrap())
            .build()
    }

    #[test]
    fn test_unstarted_board_has_no_border_probabilities() {
        let board = Board::builder().dimensions(dims(5, 5)).mine_count(5).seed(1).build();
        assert_eq!(solve_border_probabilities(&board).len(), 0);
    }

    #[test]
    fn test_exact_probabilities_via_varisat() {
        let mut board = Board::builder().dimensions(dims(5, 5)).mine_count(1).seed(11).build();
        // Perform an opening reveal first so the 1-mine layout is finalized
        let opener = coord(0, 0);
        board.apply(opener, CellAction::Reveal).unwrap();

        let mine = board
            .true_cells()
            .find_map(|(c, cell)| matches!(cell, TrueCell::Mine).then_some(c))
            .unwrap();
        let one_cell = board
            .true_cells()
            .find_map(|(c, cell)| {
                matches!(cell, TrueCell::Safe { adjacent_mines } if adjacent_mines.into_inner() == 1).then_some(c)
            })
            .unwrap();
        board.apply(one_cell, CellAction::Reveal).unwrap();

        let probs = solve_border_probabilities(&board);
        // Neighbors of the `0` opener must have 0.0 probability
        for n in board.neighbors(opener) {
            if matches!(board.player_cell(n), Ok(PlayerCell::Unrevealed | PlayerCell::Question)) {
                assert!(probs[&n].abs() < 1e-6);
            }
        }
        // Remaining unrevealed neighbors of `one_cell` (not adjacent to `opener`) share probability 1.0 equally
        let remaining_candidates: Vec<_> = board
            .neighbors(one_cell)
            .filter(|&c| {
                matches!(board.player_cell(c), Ok(PlayerCell::Unrevealed | PlayerCell::Question))
                    && !board.neighbors(opener).any(|o| o == c)
            })
            .collect();
        let expected = 1.0 / f64::from(u32::try_from(remaining_candidates.len()).unwrap());
        for n in remaining_candidates {
            assert!((probs[&n] - expected).abs() < 1e-6);
        }

        // Reveal all safe cells except one distant cell -> mine must have probability 1.0
        let mine_neighbors: Vec<_> = board.neighbors(mine).collect();
        let mut skipped = false;
        for (c, cell) in board.true_cells().collect::<Vec<_>>() {
            if matches!(cell, TrueCell::Safe { .. }) {
                if !skipped && !mine_neighbors.contains(&c) {
                    skipped = true;
                    continue;
                }
                let _ = board.apply(c, CellAction::Reveal);
            }
        }
        let probs = solve_border_probabilities(&board);
        assert!((probs[&mine] - 1.0).abs() < 1e-6);
    }
}
