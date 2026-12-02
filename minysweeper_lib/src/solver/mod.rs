//! Mine probability solver backed by `varisat`

mod dp;
mod error;
mod exact;
mod frontier;
mod probability;
mod sat;

pub use error::SolverError;
pub use probability::{CellProbability, ProbabilityMap, solve_probabilities};

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::board::{
        Board, BoardHeight, BoardWidth, CellAction, CellMark, Coord, CoordX, CoordY, Dimensions, PlayerCell, TrueCell,
    };

    fn dims(width: u8, height: u8) -> Dimensions {
        Dimensions::builder()
            .width(BoardWidth::try_new(width).unwrap())
            .height(BoardHeight::try_new(height).unwrap())
            .build()
    }

    fn coord(x: u8, y: u8) -> Coord {
        Coord::builder()
            .x(CoordX::try_new(x).unwrap())
            .y(CoordY::try_new(y).unwrap())
            .build()
    }

    #[test]
    fn test_unstarted_board_returns_exact_uniform_outside_probability() {
        let board = Board::builder().dimensions(dims(5, 5)).mine_count(5).seed(1).build();
        let probs = solve_probabilities(&board).unwrap();
        assert_eq!(probs.frontier, BTreeMap::new());
        assert_eq!(probs.outside, Some(CellProbability::Exact(0.2)));
    }

    #[test]
    fn test_exact_frontier_and_outside_probabilities() {
        let mut board = Board::from_mines(dims(5, 5), [coord(4, 4)]).unwrap();
        board.apply(coord(0, 0), CellAction::Reveal).unwrap();
        // Also reveal (3, 3) which has clue 1 bordering (2,2), (3,2), (4,2), (2,3), (4,3), (2,4), (3,4), (4,4)
        board.apply(coord(3, 3), CellAction::Reveal).unwrap();

        let probs = solve_probabilities(&board).unwrap();
        // Neighbors of (0, 0) are forced 0.0 Exact
        for n in board.neighbors(coord(0, 0)) {
            assert_eq!(probs.frontier[&n], CellProbability::Exact(0.0));
        }

        // Remaining unrevealed neighbors of (3, 3) (not adjacent to (0, 0)) share 1 mine
        let candidates: Vec<_> = board
            .neighbors(coord(3, 3))
            .filter(|&c| {
                matches!(board.player_cell(c), Ok(PlayerCell::Unrevealed))
                    && !board.neighbors(coord(0, 0)).any(|o| o == c)
            })
            .collect();
        let expected = 1.0 / f64::from(u32::try_from(candidates.len()).unwrap());
        for c in candidates {
            assert!(probs.frontier[&c].is_exact());
            assert!((probs.frontier[&c].value() - expected).abs() < 1e-9);
        }

        // Since all 1 mine MUST be inside the (3, 3) component, outside tiles are proven 0.0 Exact!
        assert_eq!(probs.outside, Some(CellProbability::Exact(0.0)));
    }

    #[test]
    fn test_global_mine_count_forces_outside_mines_when_all_remaining_are_outside() {
        // 5x5 with 2 mines at (4, 3) and (4, 4); reveal (0, 0)=0 so frontier is its 3 neighbors, leaving 2 mines outside?
        // Better: 1 mine at (4, 4), reveal rows 0..=2 -> row 2 has all 0s, frontier = row 3 (0 mines in row 3?),
        // Wait: (3, 3)=1 touches row 4! If we reveal (0,0), (1,0), (2,0) on 5x5 with 2 mines at (4,4) and (4,3),
        // wait - global count forces outside=1.0 when remaining_mines == outside_count and frontier_mines == 0!
        // Put mines at (4, 4) and (0, 4) on 5x5, reveal all cells EXCEPT (4, 4), (0, 4), and wait:
        // Put mines at (4, 4) and (3, 4); reveal row 0..=2 and (0,3),(1,3),(2,3). Wait (2,3)=1 touches (3,4).
        // Simplest: 5x5 with 1 mine at (4, 4). Reveal (0,0)..(3,3) except (4,4) and (4,3)? No, if 1 mine and 1 outside cell:
        // Put mines at (4, 4) and (0, 0)? No, let (0, 0) be mine and (2, 2) be mine?
        // Make a 5x5 board with 1 mine at (4, 4). Reveal ALL tiles except (4, 4) and (0, 4):
        // Wait (0, 4) borders revealed tiles! To make an outside tile (not bordering ANY revealed clue),
        // surround (4, 4) by UNREVEALED tiles! E.g. 5x5 with mines at (2, 2) and (4, 4):
        // Reveal (0, 0) (clue 0 -> neighbors (1,0),(0,1),(1,1) safe), wait (1,1)=1 touches (2,2)!
        // Let's reveal ONLY (0, 0)=0 and (4, 0)=0?
        // Or put 16 mines! 5x5 with mines filling rows 3 & 4 (10 mines) + ...
        // Simplest 5x5: mines at (0, 4), (1, 4), (2, 4), (3, 4), (4, 4) [5 mines]. Reveal (0, 0) -> clue 0, frontier = (1,0),(0,1),(1,1) [all safe 0].
        // Wait: outside_count = 25 - 1 - 3 = 21.
        // Instead put mines EVERYWHERE except (0, 0), (1, 0), (0, 1), (1, 1) -> wait then (0, 0) has clue 0!
        // 5x5 with 21 mines (every tile where x >= 2 || y >= 2 is a mine!).
        // Reveal (0, 0) -> clue 0 -> frontier = (1,0), (0,1), (1,1) [forced safe, 0 mines], outside = all 21 remaining tiles -> MUST all be mines (Exact(1.0))!
        let mines: Vec<Coord> = (0..5)
            .flat_map(|y| (0..5).map(move |x| coord(x, y)))
            .filter(|c| c.x().into_inner() >= 2 || c.y().into_inner() >= 2)
            .collect();
        let mut board = Board::from_mines(dims(5, 5), mines).unwrap();
        board.apply(coord(0, 0), CellAction::Reveal).unwrap();

        let probs = solve_probabilities(&board).unwrap();
        assert_eq!(probs.frontier[&coord(1, 0)], CellProbability::Exact(0.0));
        assert_eq!(probs.frontier[&coord(0, 1)], CellProbability::Exact(0.0));
        assert_eq!(probs.frontier[&coord(1, 1)], CellProbability::Exact(0.0));
        assert_eq!(probs.outside, Some(CellProbability::Exact(1.0)));
    }

    #[test]
    fn test_contradiction_detected_on_overflagged_or_impossible_board() {
        let mut board = Board::from_mines(dims(5, 5), [coord(4, 4)]).unwrap();
        board.apply(coord(0, 0), CellAction::Reveal).unwrap();
        // (0, 0) is clue 0, flagging its neighbor violates clue 0!
        board
            .apply(coord(1, 0), CellAction::SetMark(CellMark::Flagged))
            .unwrap();
        assert_eq!(solve_probabilities(&board), Err(SolverError::Contradiction));

        // More flags placed than total mines on the board
        let mut too_many_flags = Board::from_mines(dims(5, 5), [coord(4, 4)]).unwrap();
        too_many_flags
            .apply(coord(0, 0), CellAction::SetMark(CellMark::Flagged))
            .unwrap();
        too_many_flags
            .apply(coord(0, 1), CellAction::SetMark(CellMark::Flagged))
            .unwrap();
        assert_eq!(solve_probabilities(&too_many_flags), Err(SolverError::Contradiction));
    }

    #[test]
    fn test_fifty_fifty_returns_exact_half_probabilities() {
        // Mines at (3, 2), (4, 2), and (4, 4) create a symmetric pair at (4, 3)/(4, 4)
        let mut fifty_fifty = Board::from_mines(dims(5, 5), [coord(3, 2), coord(4, 2), coord(4, 4)]).unwrap();
        for (c, cell) in fifty_fifty.true_cells().collect::<Vec<_>>() {
            if matches!(cell, TrueCell::Safe { .. }) && c != coord(4, 3) {
                fifty_fifty.apply(c, CellAction::Reveal).unwrap();
            }
        }
        fifty_fifty
            .apply(coord(3, 2), CellAction::SetMark(CellMark::Flagged))
            .unwrap();
        fifty_fifty
            .apply(coord(4, 2), CellAction::SetMark(CellMark::Flagged))
            .unwrap();
        let probs = solve_probabilities(&fifty_fifty).unwrap();
        assert_eq!(probs.frontier[&coord(4, 3)], CellProbability::Exact(0.5));
        assert_eq!(probs.frontier[&coord(4, 4)], CellProbability::Exact(0.5));
        assert_eq!(probs.outside, None);
    }

    #[test]
    fn test_global_bayes_weighting_across_differing_mine_counts() {
        let mut board = Board::from_mines(dims(5, 5), [coord(0, 1), coord(3, 1)]).unwrap();
        board.apply(coord(0, 0), CellAction::Reveal).unwrap();
        board.apply(coord(2, 0), CellAction::Reveal).unwrap();

        let probs = solve_probabilities(&board).unwrap();
        assert!((probs.frontier[&coord(0, 1)].value() - (3.0 / 37.0)).abs() < 1e-12);
        assert!((probs.frontier[&coord(1, 0)].value() - (17.0 / 37.0)).abs() < 1e-12);
        assert!((probs.frontier[&coord(3, 0)].value() - (1.0 / 37.0)).abs() < 1e-12);
        assert!((probs.outside.unwrap().value() - (2.0 / 37.0)).abs() < 1e-12);
    }

    fn binom_f64(n: usize, k: usize) -> f64 {
        if k > n {
            return 0.0;
        }
        let k = k.min(n - k);
        let mut res = 1.0f64;
        for i in 0..k {
            #[allow(clippy::cast_precision_loss, reason = "small board sizes <= 2500")]
            {
                res *= ((n - i) as f64) / ((i + 1) as f64);
            }
        }
        res
    }

    #[test]
    fn test_exact_counter_matches_bruteforce_under_backtracking_conflicts() {
        // Construct overlapping clues across a 5x5 frontier where propagation encounters partial-constraint conflicts
        let mines = [coord(0, 0), coord(2, 0), coord(1, 2), coord(4, 1), coord(4, 4)];
        let mut board = Board::from_mines(dims(5, 5), mines).unwrap();
        for c in [
            coord(1, 0),
            coord(1, 1),
            coord(2, 1),
            coord(0, 2),
            coord(2, 2),
            coord(3, 2),
        ] {
            board.apply(c, CellAction::Reveal).unwrap();
        }

        let probs = solve_probabilities(&board).unwrap();

        let frontier = frontier::extract_frontier(&board).unwrap();
        let n = frontier.var_coords.len();
        assert!(n <= 18);

        let mut total_weight = 0.0f64;
        let mut var_weight = vec![0.0f64; n];
        let mut outside_weight = 0.0f64;

        for mask in 0usize..(1usize << n) {
            let k = mask.count_ones() as usize;
            if k > frontier.remaining_mines {
                continue;
            }
            let out_mines = frontier.remaining_mines - k;
            if out_mines > frontier.outside_count {
                continue;
            }

            let valid = frontier.constraints.iter().all(|c| {
                let mines_hit: usize = c
                    .var_slice()
                    .iter()
                    .filter(|&&v| (mask >> usize::from(v)) & 1 == 1)
                    .count();
                mines_hit == usize::from(c.target)
            });
            if !valid {
                continue;
            }

            let weight = binom_f64(frontier.outside_count, out_mines);
            total_weight += weight;
            for (v, slot) in var_weight.iter_mut().enumerate() {
                if (mask >> v) & 1 == 1 {
                    *slot += weight;
                }
            }
            if frontier.outside_count > 0 {
                #[allow(clippy::cast_precision_loss, reason = "small board sizes <= 2500")]
                let ratio = (out_mines as f64) / (frontier.outside_count as f64);
                outside_weight += weight * ratio;
            }
        }

        assert!(total_weight > 0.0);
        for (idx, c) in frontier.var_coords.iter().enumerate() {
            let expected = var_weight[idx] / total_weight;
            let got = probs.frontier[c];
            assert!(got.is_exact());
            assert!((got.value() - expected).abs() < 1e-9);
        }
        if frontier.outside_count > 0 {
            let expected_outside = outside_weight / total_weight;
            let got_outside = probs.outside.unwrap();
            assert!(got_outside.is_exact());
            assert!((got_outside.value() - expected_outside).abs() < 1e-9);
        }
    }

    #[test]
    fn test_solver_handles_dense_multi_seed_boards_without_panic() {
        for seed in 1u64..=16 {
            let mut board = Board::builder()
                .dimensions(dims(16, 16))
                .mine_count(40)
                .seed(seed)
                .build();
            let first = coord(u8::try_from(seed % 16).unwrap(), 7);
            board.flood_fill(first).unwrap();

            let extra_safes: Vec<_> = board
                .true_cells()
                .filter_map(|(c, cell)| matches!(cell, TrueCell::Safe { .. }).then_some(c))
                .take(8)
                .collect();
            for c in extra_safes {
                let _ = board.apply(c, CellAction::Reveal);
            }

            let probs = solve_probabilities(&board).unwrap();
            for p in probs.frontier.values() {
                assert!((0.0..=1.0).contains(&p.value()));
            }
            if let Some(outside) = probs.outside {
                assert!((0.0..=1.0).contains(&outside.value()));
            }
        }
    }

    #[test]
    fn test_grouped_exact_counter_matches_bruteforce_across_varied_boards() {
        type BoardRevealCase = (&'static [(u8, u8)], &'static [(u8, u8)]);
        let boards_and_reveals: [BoardRevealCase; 3] = [
            // Multiple symmetry groups of sizes 2 and 3 plus independent sub-component
            (&[(0, 0), (4, 0), (2, 4)], &[(1, 1), (3, 1), (0, 3), (4, 3)]),
            // Overlapping clues forming size-1, size-2, and size-4 groups
            (&[(0, 1), (2, 0), (4, 2), (1, 4)], &[(1, 1), (2, 2), (3, 1)]),
            // Single component spanning multiple clues with forced + unforced variables
            (&[(1, 0), (3, 1), (0, 3), (4, 4)], &[(0, 0), (2, 1), (1, 2), (3, 3)]),
        ];

        for (mines, reveals) in boards_and_reveals {
            let mut board = Board::from_mines(dims(5, 5), mines.iter().map(|&(x, y)| coord(x, y))).unwrap();
            for &(x, y) in reveals {
                board.apply(coord(x, y), CellAction::Reveal).unwrap();
            }

            let probs = solve_probabilities(&board).unwrap();
            let frontier = frontier::extract_frontier(&board).unwrap();
            let n = frontier.var_coords.len();
            assert!(n <= 20);

            let mut total_weight = 0.0f64;
            let mut var_weight = vec![0.0f64; n];
            let mut outside_weight = 0.0f64;

            for mask in 0usize..(1usize << n) {
                let k = mask.count_ones() as usize;
                if k > frontier.remaining_mines {
                    continue;
                }
                let out_mines = frontier.remaining_mines - k;
                if out_mines > frontier.outside_count {
                    continue;
                }
                let valid = frontier.constraints.iter().all(|c| {
                    let hit: usize = c
                        .var_slice()
                        .iter()
                        .filter(|&&v| (mask >> usize::from(v)) & 1 == 1)
                        .count();
                    hit == usize::from(c.target)
                });
                if !valid {
                    continue;
                }

                let weight = binom_f64(frontier.outside_count, out_mines);
                total_weight += weight;
                for (v, slot) in var_weight.iter_mut().enumerate() {
                    if (mask >> v) & 1 == 1 {
                        *slot += weight;
                    }
                }
                if frontier.outside_count > 0 {
                    #[allow(clippy::cast_precision_loss, reason = "small board <= 25")]
                    let ratio = (out_mines as f64) / (frontier.outside_count as f64);
                    outside_weight += weight * ratio;
                }
            }

            assert!(total_weight > 0.0);
            for (idx, c) in frontier.var_coords.iter().enumerate() {
                let expected = var_weight[idx] / total_weight;
                let got = probs.frontier[c];
                assert!(got.is_exact());
                assert!((got.value() - expected).abs() < 1e-9);
            }
            if frontier.outside_count > 0 {
                let expected_outside = outside_weight / total_weight;
                assert!((probs.outside.unwrap().value() - expected_outside).abs() < 1e-9);
            }
        }
    }

    #[test]
    fn test_duplicate_constraints_and_contradicting_duplicates() {
        // Reveal the entire 5x5 board except (0, 0) and (0, 1):
        // (1, 0) and (1, 1) share {(0, 0), (0, 1)} -> deduplicated to 1 constraint;
        // (0, 2) and (1, 2) share {(0, 1)} -> deduplicated to 1 constraint.
        let mut consistent = Board::from_mines(dims(5, 5), [coord(0, 0)]).unwrap();
        for y in 0..5u8 {
            for x in 0..5u8 {
                if !(x == 0 && (y == 0 || y == 1)) {
                    consistent.apply(coord(x, y), CellAction::Reveal).unwrap();
                }
            }
        }
        let frontier = frontier::extract_frontier(&consistent).unwrap();
        assert_eq!(frontier.constraints.len(), 2);
        let probs = solve_probabilities(&consistent).unwrap();
        assert_eq!(probs.frontier[&coord(0, 0)], CellProbability::Exact(1.0));
        assert_eq!(probs.frontier[&coord(0, 1)], CellProbability::Exact(0.0));

        // Contradictory duplicate after flagging: (1, 0) sees 1 unflagged mine, (1, 1) has extra flag at (0, 2)
        // Wait: instead flag a cell adjacent to (1, 0) ONLY via (2, 0)? Let's use (0, 0) and (2, 0) sharing (1, 0),(1, 1)
        let mut board = Board::from_mines(dims(5, 5), [coord(1, 0), coord(4, 4)]).unwrap();
        board.apply(coord(0, 0), CellAction::Reveal).unwrap();
        board.apply(coord(2, 0), CellAction::Reveal).unwrap();
        // Reveal (0, 1) and (2, 1) so (0, 0) and (2, 0) only share {(1, 0), (1, 1)}
        board.apply(coord(0, 1), CellAction::Reveal).unwrap();
        board.apply(coord(2, 1), CellAction::Reveal).unwrap();
        // Flag (3, 0) which is ONLY adjacent to (2, 0), making (2, 0)'s remaining target 0 while (0, 0)'s target is 1
        board
            .apply(coord(3, 0), CellAction::SetMark(CellMark::Flagged))
            .unwrap();
        assert_eq!(solve_probabilities(&board), Err(SolverError::Contradiction));
    }

    #[test]
    fn test_large_board_log_space_probability_conservation() {
        let mut board = Board::builder()
            .dimensions(dims(50, 50))
            .mine_count(500)
            .seed(7)
            .build();
        board.flood_fill(coord(0, 0)).unwrap();
        // Reveal several safe spots around the board to create multiple disconnected components and ~2000 outside cells
        for (c, cell) in board.true_cells().collect::<Vec<_>>().into_iter().step_by(97) {
            if matches!(cell, TrueCell::Safe { .. }) {
                let _ = board.apply(c, CellAction::Reveal);
            }
        }

        let frontier = frontier::extract_frontier(&board).unwrap();
        let probs = solve_probabilities(&board).unwrap();
        let mut expected_total = 0.0f64;
        for p in probs.frontier.values() {
            assert!(p.value().is_finite() && (0.0..=1.0).contains(&p.value()));
            expected_total += p.value();
        }
        if let Some(outside) = probs.outside {
            assert!(outside.value().is_finite() && (0.0..=1.0).contains(&outside.value()));
            #[allow(clippy::cast_precision_loss, reason = "outside_count <= 2500 fits in f64")]
            {
                expected_total += outside.value() * (frontier.outside_count as f64);
            }
        }
        #[allow(clippy::cast_precision_loss, reason = "remaining_mines <= 2500 fits in f64")]
        let target = frontier.remaining_mines as f64;
        if probs.frontier.values().all(|p| p.is_exact()) {
            assert!((expected_total - target).abs() < 1e-6);
        }
    }

    #[test]
    fn test_single_component_and_multi_component_exact_conservation() {
        // Single component: reveal (0, 1) (clue 1 across 5 neighbors) with 19 outside cells and 1 outside mine
        let mut single = Board::from_mines(dims(5, 5), [coord(0, 0), coord(4, 4)]).unwrap();
        single.apply(coord(0, 1), CellAction::Reveal).unwrap();
        let single_probs = solve_probabilities(&single).unwrap();
        assert_eq!(single_probs.frontier.len(), 5);
        for p in single_probs.frontier.values() {
            assert!(p.is_exact());
            assert!((p.value() - 0.2).abs() < 1e-12);
        }
        assert!(single_probs.outside.unwrap().is_exact());
        assert!((single_probs.outside.unwrap().value() - (1.0 / 19.0)).abs() < 1e-12);

        // Multi component: reveal (1, 0) and (4, 0) on 6x6 -> 2 disjoint 5-cell components + 24 outside cells
        let mut multi = Board::from_mines(dims(6, 6), [coord(0, 0), coord(5, 0), coord(3, 5)]).unwrap();
        multi.apply(coord(1, 0), CellAction::Reveal).unwrap();
        multi.apply(coord(4, 0), CellAction::Reveal).unwrap();
        let multi_frontier = frontier::extract_frontier(&multi).unwrap();
        let multi_probs = solve_probabilities(&multi).unwrap();
        let frontier_sum: f64 = multi_probs.frontier.values().map(|p| p.value()).sum();
        #[allow(clippy::cast_precision_loss, reason = "small board <= 36")]
        let total = frontier_sum + multi_probs.outside.unwrap().value() * (multi_frontier.outside_count as f64);
        assert!((total - 3.0).abs() < 1e-9);
    }

    #[test]
    fn test_approximate_fallback_preserves_exact_for_fixed_mine_component() {
        let mut board = Board::builder().dimensions(dims(5, 5)).mine_count(3).seed(1).build();
        let _ = board.apply(coord(0, 0), CellAction::Reveal);
        let frontier = frontier::extract_frontier(&board).unwrap();
        assert_ne!(frontier.var_coords.len(), 0);

        let fixed_sub = probability::SubComponentResult::Exact(exact::ExactComponentResult {
            global_vars: vec![0, 1],
            min_k: 1,
            ways: vec![2.0],
            mine_ways: vec![1.0, 1.0],
            stride: 1,
        });
        let approx_sub = probability::SubComponentResult::Approximate {
            vars: vec![(2, 0.25), (3, 0.75)],
        };
        let mut coords = frontier.var_coords;
        while coords.len() < 4 {
            coords.push(coord(u8::try_from(coords.len()).unwrap(), 4));
        }

        let report =
            probability::combine_approximate_fallback(&coords, vec![fixed_sub, approx_sub], 2, 10, BTreeMap::new())
                .unwrap();
        assert_eq!(report.frontier[&coords[0]], CellProbability::Exact(0.5));
        assert_eq!(report.frontier[&coords[1]], CellProbability::Exact(0.5));
        assert_eq!(report.frontier[&coords[2]], CellProbability::Approximate(0.25));
        assert_eq!(report.frontier[&coords[3]], CellProbability::Approximate(0.75));
    }

    #[test]
    fn test_zero_mines_max_mines_and_no_outside_tiles() {
        let zero_mine_board = Board::from_mines(dims(5, 5), []).unwrap();
        let zero_probs = solve_probabilities(&zero_mine_board).unwrap();
        assert!(zero_probs.frontier.is_empty());
        assert_eq!(zero_probs.outside, Some(CellProbability::Exact(0.0)));

        // 5x5 board with 24 mines -> remaining unclicked tiles have 1.0 mine probability
        let mut mines = Vec::new();
        for y in 0..5 {
            for x in 0..5 {
                if !(x == 0 && y == 0) {
                    mines.push(coord(x, y));
                }
            }
        }
        let max_mine_board = Board::from_mines(dims(5, 5), mines).unwrap();
        let max_probs = solve_probabilities(&max_mine_board).unwrap();
        assert_eq!(max_probs.outside, Some(CellProbability::Exact(24.0 / 25.0)));

        // Reveal almost entire board so all unrevealed tiles are in frontier and outside_count == 0
        let mut no_outside = Board::from_mines(dims(5, 5), [coord(4, 4)]).unwrap();
        for y in 0..5 {
            for x in 0..5 {
                if y != 4 || (x != 4 && x != 3) {
                    no_outside.apply(coord(x, y), CellAction::Reveal).unwrap();
                }
            }
        }
        let probs = solve_probabilities(&no_outside).unwrap();
        assert_eq!(probs.outside, None);
        assert_eq!(probs.frontier.get(&coord(4, 4)), Some(&CellProbability::Exact(1.0)));
        assert_eq!(probs.frontier.get(&coord(3, 4)), Some(&CellProbability::Exact(0.0)));

        // Minimum exact mines exceeding remaining global mines returns Contradiction
        let exact_over = probability::SubComponentResult::Exact(exact::ExactComponentResult {
            global_vars: vec![0, 1],
            min_k: 2,
            ways: vec![1.0],
            mine_ways: vec![1.0, 1.0],
            stride: 1,
        });
        let err = probability::combine_approximate_fallback(
            &[coord(0, 0), coord(1, 0)],
            vec![exact_over],
            1,
            5,
            BTreeMap::new(),
        )
        .unwrap_err();
        assert_eq!(err, SolverError::Contradiction);
    }
}
