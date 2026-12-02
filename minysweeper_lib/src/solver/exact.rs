//! Equivalence-class variable grouping and MRV exact component model counting

use std::collections::VecDeque;

use crate::solver::{
    error::SolverError,
    frontier::{ConnectedComponent, Constraint, CsrGraph},
};

const UNASSIGNED_GROUP: u8 = u8::MAX;

const BINOM: [[f64; 9]; 9] = {
    let mut table = [[0.0; 9]; 9];
    let mut n = 0usize;
    while n <= 8 {
        table[n][0] = 1.0;
        let mut k = 1usize;
        while k <= n {
            table[n][k] = table[n - 1][k - 1] + table[n - 1][k];
            k += 1;
        }
        n += 1;
    }
    table
};

pub(crate) struct ExactComponentResult {
    pub(crate) global_vars: Vec<u16>,
    pub(crate) min_k: usize,
    pub(crate) ways: Vec<f64>,
    pub(crate) mine_ways: Vec<f64>,
    pub(crate) stride: usize,
}

struct GroupSystem {
    ordered_vars: Vec<u16>,
    group_var_offsets: Vec<usize>,
    group_sizes: Vec<u8>,
    group_constraints: CsrGraph,
    constraint_groups: CsrGraph,
    rem_target: Vec<i8>,
    rem_unassigned: Vec<u8>,
}

fn build_group_system(
    component: &ConnectedComponent,
    constraints: &[Constraint],
    local_map: &mut [u16],
) -> GroupSystem {
    let var_count = component.vars.len();
    for (idx, &global_var) in component.vars.iter().enumerate() {
        local_map[usize::from(global_var)] = u16::try_from(idx).expect("var_count fits in u16");
    }

    let c_count = component.constraints.len();
    let mut signatures: Vec<([u16; 8], u8)> = vec![([0; 8], 0); var_count];
    let mut rem_target = Vec::with_capacity(c_count);
    let mut rem_unassigned = Vec::with_capacity(c_count);

    for (local_c, &global_c) in component.constraints.iter().enumerate() {
        let constraint = &constraints[global_c];
        let local_c_u16 = u16::try_from(local_c).expect("c_count fits in u16");
        for &global_var in constraint.var_slice() {
            let local_v = usize::from(local_map[usize::from(global_var)]);
            let (sig_list, sig_len) = &mut signatures[local_v];
            sig_list[usize::from(*sig_len)] = local_c_u16;
            *sig_len += 1;
        }
        rem_target.push(i8::try_from(constraint.target).expect("<= 8"));
        rem_unassigned.push(constraint.len);
    }

    for &global_var in &component.vars {
        local_map[usize::from(global_var)] = u16::MAX;
    }

    let mut local_vars: Vec<usize> = (0..var_count).collect();
    local_vars.sort_unstable_by_key(|&lv| (signatures[lv].1, signatures[lv].0));

    let mut raw_var_offsets = Vec::new();
    let mut raw_vars = Vec::with_capacity(var_count);
    let mut raw_sigs = Vec::new();
    let mut raw_sizes = Vec::new();
    let mut raw_c_counts = vec![0usize; c_count];

    let mut idx = 0usize;
    while idx < local_vars.len() {
        let sig = signatures[local_vars[idx]];
        let start = raw_vars.len();
        while idx < local_vars.len() && signatures[local_vars[idx]] == sig {
            raw_vars.push(component.vars[local_vars[idx]]);
            idx += 1;
        }
        let group_size = u8::try_from(raw_vars.len() - start).expect("group size <= 8");
        raw_var_offsets.push(start);
        raw_sizes.push(group_size);
        raw_sigs.push(sig);
        for &c_idx in &sig.0[..usize::from(sig.1)] {
            raw_c_counts[usize::from(c_idx)] += 1;
        }
    }
    raw_var_offsets.push(raw_vars.len());

    let raw_group_count = raw_sizes.len();
    let raw_c_graph = CsrGraph::from_counts_and_edges(
        c_count,
        &raw_c_counts,
        raw_sigs.iter().enumerate().flat_map(|(raw_g, &(sig_list, sig_len))| {
            sig_list
                .into_iter()
                .take(usize::from(sig_len))
                .map(move |c_idx| (usize::from(c_idx), raw_g))
        }),
    );

    let bfs_order = order_groups_bfs(raw_group_count, &raw_sigs, &raw_c_graph);
    assemble_ordered_group_system(
        &bfs_order,
        &raw_var_offsets,
        &raw_vars,
        &raw_sizes,
        &raw_sigs,
        &raw_c_counts,
        rem_target,
        rem_unassigned,
    )
}

fn order_groups_bfs(group_count: usize, raw_sigs: &[([u16; 8], u8)], raw_c_graph: &CsrGraph) -> Vec<usize> {
    let mut visited = vec![false; group_count];
    let mut order = Vec::with_capacity(group_count);
    let mut queue = VecDeque::new();

    let first_start = (0..group_count).max_by_key(|&g| raw_sigs[g].1).unwrap_or(0);
    for candidate in std::iter::once(first_start).chain(0..group_count) {
        if visited[candidate] {
            continue;
        }
        visited[candidate] = true;
        queue.push_back(candidate);
        while let Some(raw_g) = queue.pop_front() {
            order.push(raw_g);
            let (sig_list, sig_len) = raw_sigs[raw_g];
            for &c_idx in &sig_list[..usize::from(sig_len)] {
                for &neighbor_g in raw_c_graph.neighbors(usize::from(c_idx)) {
                    if !visited[neighbor_g] {
                        visited[neighbor_g] = true;
                        queue.push_back(neighbor_g);
                    }
                }
            }
        }
    }

    order
}

#[allow(clippy::too_many_arguments, reason = "CSR assembly helper")]
fn assemble_ordered_group_system(
    bfs_order: &[usize],
    raw_var_offsets: &[usize],
    raw_vars: &[u16],
    raw_sizes: &[u8],
    raw_sigs: &[([u16; 8], u8)],
    c_counts: &[usize],
    rem_target: Vec<i8>,
    rem_unassigned: Vec<u8>,
) -> GroupSystem {
    let group_count = bfs_order.len();
    let c_count = c_counts.len();

    let mut ordered_vars = Vec::with_capacity(raw_vars.len());
    let mut group_var_offsets = Vec::with_capacity(group_count + 1);
    let mut group_sizes = Vec::with_capacity(group_count);
    let mut group_c_counts = Vec::with_capacity(group_count);

    for &raw_g in bfs_order {
        group_var_offsets.push(ordered_vars.len());
        ordered_vars.extend_from_slice(&raw_vars[raw_var_offsets[raw_g]..raw_var_offsets[raw_g + 1]]);
        group_sizes.push(raw_sizes[raw_g]);
        group_c_counts.push(usize::from(raw_sigs[raw_g].1));
    }
    group_var_offsets.push(ordered_vars.len());

    let group_constraints = CsrGraph::from_counts_and_edges(
        group_count,
        &group_c_counts,
        bfs_order.iter().enumerate().flat_map(|(g, &raw_g)| {
            let (sig_list, sig_len) = raw_sigs[raw_g];
            sig_list
                .into_iter()
                .take(usize::from(sig_len))
                .map(move |c_idx| (g, usize::from(c_idx)))
        }),
    );

    let constraint_groups = CsrGraph::from_counts_and_edges(
        c_count,
        c_counts,
        (0..group_count).flat_map(|g| group_constraints.neighbors(g).iter().map(move |&c| (c, g))),
    );

    GroupSystem {
        ordered_vars,
        group_var_offsets,
        group_sizes,
        group_constraints,
        constraint_groups,
        rem_target,
        rem_unassigned,
    }
}

struct ExactCounter<'a> {
    group_count: usize,
    group_sizes: &'a [u8],
    group_constraints: &'a CsrGraph,
    constraint_groups: &'a CsrGraph,
    max_mines: usize,
    node_limit: usize,
    assign: Vec<u8>,
    rem_target: Vec<i8>,
    rem_unassigned: Vec<u8>,
    trail_groups: Vec<usize>,
    mine_count: usize,
    nodes_visited: usize,
    aborted: bool,
    ways: Vec<f64>,
    group_mine_ways: Vec<f64>,
}

enum NextBranch {
    Complete,
    Contradiction,
    Group {
        first_unassigned: usize,
        group: usize,
        lo: u8,
        hi: u8,
    },
}

impl ExactCounter<'_> {
    fn pick_next_group(&self, hint: usize) -> NextBranch {
        let mut first_unassigned = hint;
        while first_unassigned < self.group_count && self.assign[first_unassigned] != UNASSIGNED_GROUP {
            first_unassigned += 1;
        }
        if first_unassigned == self.group_count {
            return NextBranch::Complete;
        }

        let mut best: Option<(usize, u8, u8, u8)> = None;
        for group in first_unassigned..self.group_count {
            if self.assign[group] != UNASSIGNED_GROUP {
                continue;
            }
            let Some((lo, hi)) = self.group_mine_bounds(group) else {
                return NextBranch::Contradiction;
            };
            let span = hi - lo;
            if best.is_none_or(|(_, best_span, _, _)| span < best_span) {
                best = Some((group, span, lo, hi));
                if span == 0 {
                    break;
                }
            }
        }

        let Some((group, _, lo, hi)) = best else {
            return NextBranch::Complete;
        };
        NextBranch::Group {
            first_unassigned,
            group,
            lo,
            hi,
        }
    }

    fn search(&mut self, hint: usize, multiplicity: f64) {
        if self.aborted {
            return;
        }
        self.nodes_visited += 1;
        if self.nodes_visited > self.node_limit {
            self.aborted = true;
            return;
        }

        match self.pick_next_group(hint) {
            NextBranch::Complete => {
                let stride = self.max_mines + 1;
                let updated = self.ways[self.mine_count] + multiplicity;
                if !updated.is_finite() {
                    self.aborted = true;
                    return;
                }
                self.ways[self.mine_count] = updated;
                for (g, &mines) in self.assign.iter().enumerate() {
                    if mines > 0 {
                        let contrib = (multiplicity * f64::from(mines)) / f64::from(self.group_sizes[g]);
                        self.group_mine_ways[g * stride + self.mine_count] += contrib;
                    }
                }
            }
            NextBranch::Contradiction => {}
            NextBranch::Group {
                first_unassigned,
                group,
                lo,
                hi,
            } => {
                let next_hint = if group == first_unassigned {
                    first_unassigned + 1
                } else {
                    first_unassigned
                };
                for mines in lo..=hi {
                    if let Some((saved_len, processed, prop_mult)) = self.propagate_assign(group, mines) {
                        let next_mult = multiplicity * prop_mult;
                        if next_mult.is_finite() {
                            self.search(next_hint, next_mult);
                        } else {
                            self.aborted = true;
                        }
                        self.undo_trail(saved_len, processed, None);
                        if self.aborted {
                            return;
                        }
                    }
                }
            }
        }
    }

    fn group_mine_bounds(&self, group: usize) -> Option<(u8, u8)> {
        let size = i16::from(self.group_sizes[group]);
        let mut lo = 0i16;
        let mut hi = size.min(i16::try_from(self.max_mines - self.mine_count).unwrap_or(size));

        for &c_idx in self.group_constraints.neighbors(group) {
            let target = i16::from(self.rem_target[c_idx]);
            let other_unassigned = i16::from(self.rem_unassigned[c_idx]) - size;
            lo = lo.max(target - other_unassigned);
            hi = hi.min(target);
            if lo > hi {
                return None;
            }
        }

        Some((
            u8::try_from(lo).expect("0 <= lo <= 8"),
            u8::try_from(hi).expect("0 <= hi <= 8"),
        ))
    }

    fn push_forced_group(&mut self, group: usize, mines: u8, prop_mult: &mut f64) -> bool {
        let mines_usize = usize::from(mines);
        if self.mine_count + mines_usize > self.max_mines {
            return false;
        }
        let size = usize::from(self.group_sizes[group]);
        self.assign[group] = mines;
        self.mine_count += mines_usize;
        self.trail_groups.push(group);
        *prop_mult *= BINOM[size][mines_usize];
        true
    }

    fn propagate_assign(&mut self, root_group: usize, root_mines: u8) -> Option<(usize, usize, f64)> {
        let saved_len = self.trail_groups.len();
        let mut prop_mult = 1.0f64;
        if !self.push_forced_group(root_group, root_mines, &mut prop_mult) {
            return None;
        }

        let mut processed = saved_len;
        while processed < self.trail_groups.len() {
            let group = self.trail_groups[processed];
            let g_size = self.group_sizes[group];
            let g_mines = i8::try_from(self.assign[group]).expect("<= 8");
            let mut applied_for_group = 0usize;

            for &c_idx in self.group_constraints.neighbors(group) {
                self.rem_unassigned[c_idx] -= g_size;
                self.rem_target[c_idx] -= g_mines;
                applied_for_group += 1;

                let target = self.rem_target[c_idx];
                let unassigned = i8::try_from(self.rem_unassigned[c_idx]).expect("<= 8");
                if target < 0 || target > unassigned {
                    self.undo_trail(saved_len, processed, Some((group, applied_for_group)));
                    return None;
                }

                if unassigned == 0 {
                    continue;
                }

                if target == 0 || target == unassigned {
                    let force_all = target == unassigned;
                    for &neighbor_g in self.constraint_groups.neighbors(c_idx) {
                        if self.assign[neighbor_g] == UNASSIGNED_GROUP {
                            let forced_m = if force_all { self.group_sizes[neighbor_g] } else { 0 };
                            if !self.push_forced_group(neighbor_g, forced_m, &mut prop_mult) {
                                self.undo_trail(saved_len, processed, Some((group, applied_for_group)));
                                return None;
                            }
                        }
                    }
                } else {
                    // Since every group has size >= 1, a single unassigned group of size == unassigned
                    // cannot coexist with any other unassigned or queued group on this constraint.
                    for &neighbor_g in self.constraint_groups.neighbors(c_idx) {
                        if self.assign[neighbor_g] == UNASSIGNED_GROUP
                            && i8::try_from(self.group_sizes[neighbor_g]).expect("<= 8") == unassigned
                        {
                            let forced_m = u8::try_from(target).expect("0 < target < unassigned");
                            if !self.push_forced_group(neighbor_g, forced_m, &mut prop_mult) {
                                self.undo_trail(saved_len, processed, Some((group, applied_for_group)));
                                return None;
                            }
                            break;
                        }
                    }
                }
            }
            processed += 1;
        }

        Some((saved_len, processed, prop_mult))
    }

    fn undo_group_constraints(&mut self, group: usize, applied_count: usize) {
        let g_size = self.group_sizes[group];
        let g_mines = i8::try_from(self.assign[group]).expect("<= 8");
        for &c_idx in &self.group_constraints.neighbors(group)[..applied_count] {
            self.rem_unassigned[c_idx] += g_size;
            self.rem_target[c_idx] += g_mines;
        }
    }

    fn undo_trail(&mut self, saved_len: usize, processed: usize, partial: Option<(usize, usize)>) {
        if let Some((group, applied_count)) = partial {
            self.undo_group_constraints(group, applied_count);
        }
        for idx in saved_len..processed {
            let group = self.trail_groups[idx];
            let count = self.group_constraints.neighbors(group).len();
            self.undo_group_constraints(group, count);
        }
        for &group in &self.trail_groups[saved_len..] {
            self.mine_count -= usize::from(self.assign[group]);
            self.assign[group] = UNASSIGNED_GROUP;
        }
        self.trail_groups.truncate(saved_len);
    }
}

pub(crate) fn count_component_exact(
    component: &ConnectedComponent,
    constraints: &[Constraint],
    max_global_mines: usize,
    node_limit: usize,
    local_map: &mut [u16],
) -> Result<Option<ExactComponentResult>, SolverError> {
    let var_count = component.vars.len();
    let system = build_group_system(component, constraints, local_map);
    let group_count = system.group_sizes.len();
    let max_mines = var_count.min(max_global_mines);
    let stride = max_mines + 1;

    let mut counter = ExactCounter {
        group_count,
        group_sizes: &system.group_sizes,
        group_constraints: &system.group_constraints,
        constraint_groups: &system.constraint_groups,
        max_mines,
        node_limit,
        assign: vec![UNASSIGNED_GROUP; group_count],
        rem_target: system.rem_target,
        rem_unassigned: system.rem_unassigned,
        trail_groups: Vec::with_capacity(group_count),
        mine_count: 0,
        nodes_visited: 0,
        aborted: false,
        ways: vec![0.0; stride],
        group_mine_ways: vec![0.0; group_count * stride],
    };

    counter.search(0, 1.0);
    debug_assert_eq!(counter.trail_groups.len(), 0);

    if counter.aborted {
        return Ok(None);
    }

    let Some(min_k) = counter.ways.iter().position(|&w| w > 0.0) else {
        return Err(SolverError::Contradiction);
    };
    let max_k = counter.ways.iter().rposition(|&w| w > 0.0).unwrap_or(min_k);
    let compact_stride = max_k - min_k + 1;

    let max_way = counter.ways[min_k..=max_k].iter().copied().fold(0.0f64, f64::max);
    if !max_way.is_finite() || max_way <= 0.0 {
        return Ok(None);
    }
    let ways: Vec<f64> = counter.ways[min_k..=max_k].iter().map(|&w| w / max_way).collect();
    let mut mine_ways = vec![0.0; var_count * compact_stride];
    for (g, &size) in system.group_sizes.iter().enumerate() {
        let var_start = system.group_var_offsets[g];
        let var_end = var_start + usize::from(size);
        let group_base = g * stride + min_k;
        for v in var_start..var_end {
            let out_base = v * compact_stride;
            for k_offset in 0..compact_stride {
                mine_ways[out_base + k_offset] = counter.group_mine_ways[group_base + k_offset] / max_way;
            }
        }
    }

    Ok(Some(ExactComponentResult {
        global_vars: system.ordered_vars,
        min_k,
        ways,
        mine_ways,
        stride: compact_stride,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_exact_counter_aborts_on_node_limit() {
        let constraints = vec![
            Constraint {
                vars: [0, 1, 2, 0, 0, 0, 0, 0],
                len: 3,
                target: 1,
            },
            Constraint {
                vars: [1, 2, 3, 0, 0, 0, 0, 0],
                len: 3,
                target: 2,
            },
        ];
        let component = ConnectedComponent {
            vars: vec![0, 1, 2, 3],
            constraints: vec![0, 1],
        };
        let mut local_map = vec![u16::MAX; 4];

        let limited = count_component_exact(&component, &constraints, 4, 1, &mut local_map).unwrap();
        assert!(limited.is_none());
        assert_eq!(local_map, [u16::MAX; 4]);

        let exact = count_component_exact(&component, &constraints, 4, 100, &mut local_map)
            .unwrap()
            .expect("node limit 100 succeeds on small component");
        assert_eq!(exact.min_k, 2);
        assert_eq!(local_map, [u16::MAX; 4]);
    }
}
