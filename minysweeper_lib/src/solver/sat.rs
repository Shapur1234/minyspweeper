//! `varisat` CDCL backbone solver for proving forced safe and mine cells

use varisat::{ExtendFormula, Lit, Solver, Var};

use crate::solver::{
    error::SolverError,
    frontier::{ConnectedComponent, Constraint},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ForcedState {
    Mine,
    Safe,
}

pub(crate) fn build_component_solver(
    component: &ConnectedComponent,
    constraints: &[Constraint],
    local_map: &mut [u16],
) -> Result<Solver<'static>, SolverError> {
    for (local_idx, &global_var) in component.vars.iter().enumerate() {
        local_map[usize::from(global_var)] = u16::try_from(local_idx).expect("component var fits in u16");
    }

    let mut solver = Solver::new();
    let mut local_vars = [Var::from_index(0); 8];

    for &constraint_idx in &component.constraints {
        let constraint = &constraints[constraint_idx];
        let count = usize::from(constraint.len);
        let target = usize::from(constraint.target);
        if target > count {
            for &global_var in &component.vars {
                local_map[usize::from(global_var)] = u16::MAX;
            }
            return Err(SolverError::Contradiction);
        }
        for (slot, &global_var) in constraint.var_slice().iter().enumerate() {
            let local = usize::from(local_map[usize::from(global_var)]);
            local_vars[slot] = Var::from_index(local);
        }
        add_exact_cardinality_clauses(&mut solver, &local_vars[..count], target);
    }

    for &global_var in &component.vars {
        local_map[usize::from(global_var)] = u16::MAX;
    }

    Ok(solver)
}

pub(crate) fn find_forced_variables(
    component: &ConnectedComponent,
    constraints: &[Constraint],
    local_map: &mut [u16],
) -> Result<Vec<(u16, ForcedState)>, SolverError> {
    let var_count = component.vars.len();
    if var_count == 1 {
        let mut expected = None;
        for &constraint_idx in &component.constraints {
            let constraint = &constraints[constraint_idx];
            if constraint.target > constraint.len {
                return Err(SolverError::Contradiction);
            }
            match expected {
                Some(prev) if prev != constraint.target => return Err(SolverError::Contradiction),
                Some(_) => {}
                None => expected = Some(constraint.target),
            }
        }
        let state = if expected == Some(1) {
            ForcedState::Mine
        } else {
            ForcedState::Safe
        };
        return Ok(vec![(component.vars[0], state)]);
    }

    let mut solver = build_component_solver(component, constraints, local_map)?;

    if !matches!(solver.solve(), Ok(true)) {
        return Err(SolverError::Contradiction);
    }

    let mut seen_mine = vec![false; var_count];
    let mut seen_safe = vec![false; var_count];
    if let Some(model) = solver.model() {
        record_model(&model, var_count, &mut seen_mine, &mut seen_safe);
    }

    let mut forced = Vec::new();

    for (local_idx, &global_var) in component.vars.iter().enumerate() {
        if !seen_mine[local_idx] {
            let var = Var::from_index(local_idx);
            solver.assume(&[Lit::from_var(var, true)]);
            if matches!(solver.solve(), Ok(true)) {
                if let Some(model) = solver.model() {
                    record_model(&model, var_count, &mut seen_mine, &mut seen_safe);
                }
            } else {
                seen_safe[local_idx] = true;
                solver.add_clause(&[Lit::from_var(var, false)]);
                forced.push((global_var, ForcedState::Safe));
                continue;
            }
        }

        if !seen_safe[local_idx] {
            let var = Var::from_index(local_idx);
            solver.assume(&[Lit::from_var(var, false)]);
            if matches!(solver.solve(), Ok(true)) {
                if let Some(model) = solver.model() {
                    record_model(&model, var_count, &mut seen_mine, &mut seen_safe);
                }
            } else {
                seen_mine[local_idx] = true;
                solver.add_clause(&[Lit::from_var(var, true)]);
                forced.push((global_var, ForcedState::Mine));
            }
        }
    }

    Ok(forced)
}

fn record_model(model: &[Lit], var_count: usize, seen_mine: &mut [bool], seen_safe: &mut [bool]) {
    for &lit in model {
        let idx = lit.var().index();
        if idx < var_count {
            if lit.is_positive() {
                seen_mine[idx] = true;
            } else {
                seen_safe[idx] = true;
            }
        }
    }
}

pub(crate) fn add_exact_cardinality_clauses(solver: &mut Solver<'_>, vars: &[Var], target: usize) {
    let count = vars.len();
    if count == 0 {
        return;
    }
    if target < count {
        for_each_combination(count, target + 1, &mut |indices| {
            let mut clause = [Lit::from_var(vars[0], false); 8];
            for (slot, &idx) in indices.iter().enumerate() {
                clause[slot] = Lit::from_var(vars[idx], false);
            }
            solver.add_clause(&clause[..indices.len()]);
        });
    }

    if target > 0 {
        for_each_combination(count, count - target + 1, &mut |indices| {
            let mut clause = [Lit::from_var(vars[0], true); 8];
            for (slot, &idx) in indices.iter().enumerate() {
                clause[slot] = Lit::from_var(vars[idx], true);
            }
            solver.add_clause(&clause[..indices.len()]);
        });
    }
}

fn for_each_combination(total: usize, choose: usize, callback: &mut impl FnMut(&[usize])) {
    fn recurse(
        start: usize,
        total: usize,
        choose: usize,
        current: &mut [usize; 8],
        depth: usize,
        callback: &mut impl FnMut(&[usize]),
    ) {
        if depth == choose {
            callback(&current[..depth]);
            return;
        }
        let remaining_needed = choose - depth;
        for i in start..=(total - remaining_needed) {
            current[depth] = i;
            recurse(i + 1, total, choose, current, depth + 1, callback);
        }
    }

    if choose <= total {
        let mut current = [0usize; 8];
        recurse(0, total, choose, &mut current, 0, callback);
    }
}
