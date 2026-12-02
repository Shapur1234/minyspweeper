//! Frontier extraction and connected-component decomposition

use std::collections::VecDeque;

use crate::{
    board::{Board, Coord, CoordX, CoordY, MAX_PLAYABLE_CELLS, PLAYER_FLAGGED, PLAYER_QUESTION, PLAYER_UNREVEALED},
    solver::error::SolverError,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Constraint {
    pub(crate) vars: [u16; 8],
    pub(crate) len: u8,
    pub(crate) target: u8,
}

impl Constraint {
    pub(crate) fn var_slice(&self) -> &[u16] {
        &self.vars[..usize::from(self.len)]
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Frontier {
    pub(crate) var_coords: Vec<Coord>,
    pub(crate) constraints: Vec<Constraint>,
    pub(crate) outside_count: usize,
    pub(crate) remaining_mines: usize,
}

#[derive(Debug, Clone)]
pub(crate) struct ConnectedComponent {
    pub(crate) vars: Vec<u16>,
    pub(crate) constraints: Vec<usize>,
}

pub(crate) fn extract_frontier(board: &Board) -> Result<Frontier, SolverError> {
    let dims = board.dimensions();
    let width = dims.width().into_inner();
    let height = dims.height().into_inner();

    let mut var_ids = [u16::MAX; MAX_PLAYABLE_CELLS];
    let mut var_coords = Vec::new();
    let mut constraints = Vec::new();
    let mut total_flags = 0usize;
    let mut total_clickable = 0usize;

    for y in 0..height {
        for x in 0..width {
            let raw = board.raw_player_byte(x, y);
            if raw == PLAYER_FLAGGED {
                total_flags += 1;
                continue;
            }
            if raw == PLAYER_UNREVEALED || raw == PLAYER_QUESTION {
                total_clickable += 1;
                continue;
            }
            if raw > 8 {
                continue;
            }

            let mut vars = [0u16; 8];
            let mut var_len = 0usize;
            let mut flagged_neighbors = 0u8;

            for dy in -1i16..=1 {
                for dx in -1i16..=1 {
                    if dx == 0 && dy == 0 {
                        continue;
                    }
                    let nx = i16::from(x) + dx;
                    let ny = i16::from(y) + dy;
                    if nx < 0 || ny < 0 || nx >= i16::from(width) || ny >= i16::from(height) {
                        continue;
                    }
                    let neighbor_col = u8::try_from(nx).expect("nx < width");
                    let neighbor_row = u8::try_from(ny).expect("ny < height");
                    let neighbor_state = board.raw_player_byte(neighbor_col, neighbor_row);
                    if neighbor_state == PLAYER_FLAGGED {
                        flagged_neighbors += 1;
                    } else if neighbor_state == PLAYER_UNREVEALED || neighbor_state == PLAYER_QUESTION {
                        let flat = usize::from(neighbor_row) * usize::from(width) + usize::from(neighbor_col);
                        let var_id = if var_ids[flat] == u16::MAX {
                            let next = u16::try_from(var_coords.len()).expect("MAX_PLAYABLE_CELLS fits in u16");
                            let coord = Coord::builder()
                                .x(CoordX::try_new(neighbor_col).expect("nx < 50"))
                                .y(CoordY::try_new(neighbor_row).expect("ny < 50"))
                                .build();
                            var_coords.push(coord);
                            var_ids[flat] = next;
                            next
                        } else {
                            var_ids[flat]
                        };
                        vars[var_len] = var_id;
                        var_len += 1;
                    }
                }
            }

            let Some(target) = raw.checked_sub(flagged_neighbors) else {
                return Err(SolverError::Contradiction);
            };
            if usize::from(target) > var_len {
                return Err(SolverError::Contradiction);
            }
            if var_len > 0 {
                vars[..var_len].sort_unstable();
                constraints.push(Constraint {
                    vars,
                    len: u8::try_from(var_len).expect("at most 8 neighbors"),
                    target,
                });
            }
        }
    }

    dedup_constraints(&mut constraints)?;

    let Some(remaining_mines) = usize::from(board.mine_count()).checked_sub(total_flags) else {
        return Err(SolverError::Contradiction);
    };
    let outside_count = total_clickable - var_coords.len();

    Ok(Frontier {
        var_coords,
        constraints,
        outside_count,
        remaining_mines,
    })
}

pub(crate) fn dedup_constraints(constraints: &mut Vec<Constraint>) -> Result<(), SolverError> {
    if constraints.len() <= 1 {
        return Ok(());
    }
    constraints.sort_unstable_by_key(|constraint| (constraint.len, constraint.vars, constraint.target));

    let mut write_index = 1usize;
    for read_index in 1..constraints.len() {
        let prev = constraints[write_index - 1];
        let cur = constraints[read_index];
        if prev.len == cur.len && prev.var_slice() == cur.var_slice() {
            if prev.target != cur.target {
                return Err(SolverError::Contradiction);
            }
            continue;
        }
        constraints[write_index] = cur;
        write_index += 1;
    }
    constraints.truncate(write_index);
    Ok(())
}

/// Flat compressed sparse row (CSR) adjacency list for cache-friendly BFS and propagation
#[derive(Debug, Clone)]
pub(crate) struct CsrGraph {
    offsets: Vec<usize>,
    data: Vec<usize>,
}

impl CsrGraph {
    pub(crate) fn from_counts_and_edges(
        node_count: usize,
        counts: &[usize],
        edges: impl IntoIterator<Item = (usize, usize)>,
    ) -> Self {
        let mut offsets = vec![0usize; node_count + 1];
        for i in 0..node_count {
            offsets[i + 1] = offsets[i] + counts[i];
        }
        let mut cursor = offsets[..node_count].to_vec();
        let mut data = vec![0usize; offsets[node_count]];
        for (node, target) in edges {
            data[cursor[node]] = target;
            cursor[node] += 1;
        }
        Self { offsets, data }
    }

    pub(crate) fn neighbors(&self, node: usize) -> &[usize] {
        &self.data[self.offsets[node]..self.offsets[node + 1]]
    }
}

pub(crate) fn split_components(var_count: usize, constraints: &[Constraint]) -> Vec<ConnectedComponent> {
    if var_count == 0 || constraints.is_empty() {
        return Vec::new();
    }

    let mut counts = vec![0usize; var_count];
    for constraint in constraints {
        for &var_id in constraint.var_slice() {
            counts[usize::from(var_id)] += 1;
        }
    }

    let var_to_constraints = CsrGraph::from_counts_and_edges(
        var_count,
        &counts,
        constraints
            .iter()
            .enumerate()
            .flat_map(|(constraint_index, constraint)| {
                constraint
                    .var_slice()
                    .iter()
                    .map(move |&var_id| (usize::from(var_id), constraint_index))
            }),
    );

    let mut visited_vars = vec![false; var_count];
    let mut visited_constraints = vec![false; constraints.len()];
    let mut queue = VecDeque::new();
    let mut components = Vec::new();

    for start_var in 0..var_count {
        if visited_vars[start_var] || counts[start_var] == 0 {
            continue;
        }

        let mut component_vars = Vec::new();
        let mut component_constraints = Vec::new();
        visited_vars[start_var] = true;
        queue.push_back(start_var);

        while let Some(var_index) = queue.pop_front() {
            component_vars.push(u16::try_from(var_index).expect("var_count fits in u16"));
            for &constraint_index in var_to_constraints.neighbors(var_index) {
                if visited_constraints[constraint_index] {
                    continue;
                }
                visited_constraints[constraint_index] = true;
                component_constraints.push(constraint_index);
                for &next_var in constraints[constraint_index].var_slice() {
                    let next_var_index = usize::from(next_var);
                    if !visited_vars[next_var_index] {
                        visited_vars[next_var_index] = true;
                        queue.push_back(next_var_index);
                    }
                }
            }
        }

        components.push(ConnectedComponent {
            vars: component_vars,
            constraints: component_constraints,
        });
    }

    components
}
