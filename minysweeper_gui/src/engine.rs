//! Background game engine worker communicated with over async `kanal` channels

use gpui::{BackgroundExecutor, Task};
#[cfg(any(feature = "pattern", feature = "solver"))]
use minysweeper_lib::board::CellMark;
use minysweeper_lib::board::{Board, CellAction, Coord, Dimensions, GameStatus, PlayerCell, StepOutcome, TrueCell};
#[cfg(feature = "pattern")]
use minysweeper_lib::pattern::{BuiltinMatchCounts, BuiltinRule, PatternRule, RuleMatch, standard_patterns};
#[cfg(feature = "solver")]
use minysweeper_lib::solver::{CellProbability, solve_probabilities};

#[cfg(feature = "pattern")]
use crate::patterns::{BuiltinSettings, EditorDraft, HighlightKind, RuleMatchCounts};

#[cfg(feature = "pattern")]
const MAX_BOARD_CELLS: usize = 50 * 50;
#[cfg(any(feature = "pattern", feature = "solver"))]
const MAX_MARK_ONLY_PASSES: usize = 8;

/// Terminal outcome for a finished board
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GameOutcome {
    Won,
    Lost { exploded_at: Coord },
}

/// Single-byte UI tile state omitting hidden mine locations during active play
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u8)]
pub(crate) enum TileVisual {
    Revealed0 = 0,
    Revealed1 = 1,
    Revealed2 = 2,
    Revealed3 = 3,
    Revealed4 = 4,
    Revealed5 = 5,
    Revealed6 = 6,
    Revealed7 = 7,
    Revealed8 = 8,
    #[default]
    Unrevealed = 9,
    Question = 10,
    Flagged = 11,
    ExplodedMine = 12,
    Mine = 13,
    WrongFlag = 14,
    WonFlag = 15,
}

impl TileVisual {
    pub(crate) const fn is_clickable(self) -> bool {
        matches!(self, Self::Unrevealed | Self::Question)
    }

    pub(crate) const fn is_markable(self) -> bool {
        matches!(self, Self::Unrevealed | Self::Flagged | Self::Question)
    }

    pub(crate) const fn is_revealed(self) -> bool {
        (self as u8) <= 8
    }

    pub(crate) const fn revealed_clue(self) -> Option<u8> {
        if self.is_revealed() { Some(self as u8) } else { None }
    }

    fn from_board_cell(player: PlayerCell, truth: TrueCell, outcome: Option<GameOutcome>, coord: Coord) -> Self {
        let base = match player {
            PlayerCell::Revealed { adjacent_mines } => match adjacent_mines.into_inner() {
                0 => Self::Revealed0,
                1 => Self::Revealed1,
                2 => Self::Revealed2,
                3 => Self::Revealed3,
                4 => Self::Revealed4,
                5 => Self::Revealed5,
                6 => Self::Revealed6,
                7 => Self::Revealed7,
                _ => Self::Revealed8,
            },
            PlayerCell::Unrevealed | PlayerCell::OutOfBounds => Self::Unrevealed,
            PlayerCell::Question => Self::Question,
            PlayerCell::Flagged => Self::Flagged,
        };

        match outcome {
            Some(GameOutcome::Lost { exploded_at }) => {
                if coord == exploded_at {
                    Self::ExplodedMine
                } else if matches!(truth, TrueCell::Mine) && player != PlayerCell::Flagged {
                    Self::Mine
                } else if player == PlayerCell::Flagged && !matches!(truth, TrueCell::Mine) {
                    Self::WrongFlag
                } else {
                    base
                }
            }
            Some(GameOutcome::Won) => {
                if player == PlayerCell::Flagged || matches!(truth, TrueCell::Mine) {
                    Self::WonFlag
                } else {
                    base
                }
            }
            None => base,
        }
    }
}

/// Minimal UI-side board projection synchronized through engine delta events
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BoardView {
    pub(crate) dimensions: Dimensions,
    pub(crate) mine_count: u16,
    pub(crate) status: GameStatus,
    pub(crate) outcome: Option<GameOutcome>,
    cells: Box<[TileVisual]>,
}

impl BoardView {
    pub(crate) fn new_unrevealed(dimensions: Dimensions, mine_count: u16) -> Self {
        let total_cells = dimensions.cell_count();
        let clamped_mines = mine_count.min(dimensions.max_mines());
        Self {
            dimensions,
            mine_count: clamped_mines,
            status: GameStatus::Playing {
                remaining_safe_tiles: total_cells.saturating_sub(clamped_mines),
                flags_placed: 0,
            },
            outcome: None,
            cells: vec![TileVisual::Unrevealed; usize::from(total_cells)].into_boxed_slice(),
        }
    }

    pub(crate) fn cell_at_index(&self, index: usize) -> TileVisual {
        self.cells.get(index).copied().unwrap_or(TileVisual::Unrevealed)
    }

    pub(crate) fn get(&self, coord: Coord) -> TileVisual {
        let idx = coord.flat_index(self.dimensions.width());
        self.cell_at_index(idx)
    }

    pub(crate) fn apply_delta(
        &mut self,
        status: GameStatus,
        outcome: Option<GameOutcome>,
        changed_cells: &[(u16, TileVisual)],
    ) {
        self.status = status;
        self.outcome = outcome;
        for &(index, visual) in changed_cells {
            if let Some(slot) = self.cells.get_mut(usize::from(index)) {
                *slot = visual;
            }
        }
    }
}

/// Request envelope pairing a monotonic sequence ID with an engine command
#[derive(Debug, Clone)]
pub(crate) struct EngineRequest {
    pub(crate) id: u64,
    pub(crate) command: EngineCommand,
}

/// Minimal commands sent from the UI thread to the engine worker thread
#[derive(Debug, Clone)]
pub(crate) enum EngineCommand {
    StartGame {
        generation: u64,
        dimensions: Dimensions,
        mine_count: u16,
    },
    ReturnToMenu {
        generation: u64,
    },
    Reveal {
        generation: u64,
        coord: Coord,
    },
    CycleMark {
        generation: u64,
        coord: Coord,
    },
    Chord {
        generation: u64,
        coord: Coord,
    },
    FlagChord {
        generation: u64,
        coord: Coord,
    },
    #[cfg(feature = "solver")]
    SetProbabilitiesEnabled(bool),
    #[cfg(feature = "solver")]
    SetAutoSolveCertain(bool),
    #[cfg(feature = "pattern")]
    SetBuiltinRule {
        rule: BuiltinRule,
        auto: bool,
        highlight: bool,
    },
    #[cfg(feature = "pattern")]
    RunBuiltinRule {
        generation: u64,
        rule: BuiltinRule,
    },
    #[cfg(feature = "pattern")]
    SetEditorPreview(Option<Box<EditorDraft>>),
    #[cfg(feature = "pattern")]
    AddUserRule {
        id: usize,
        name: Box<str>,
        draft: Box<EditorDraft>,
    },
    #[cfg(feature = "pattern")]
    SetUserRule {
        id: usize,
        auto: bool,
        highlight: bool,
    },
    #[cfg(feature = "pattern")]
    RunUserRule {
        generation: u64,
        id: usize,
    },
    #[cfg(feature = "pattern")]
    RemoveUserRule {
        id: usize,
    },
    #[cfg(test)]
    LoadBoard {
        generation: u64,
        board: Box<Board>,
    },
}

/// Minimal state deltas streamed asynchronously from the engine thread to the UI thread
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum EngineEvent {
    BoardReset {
        generation: u64,
        dimensions: Dimensions,
        mine_count: u16,
        status: GameStatus,
    },
    BoardDelta {
        generation: u64,
        status: GameStatus,
        outcome: Option<GameOutcome>,
        notice: Option<String>,
        changed_cells: Vec<(u16, TileVisual)>,
    },
    #[cfg(feature = "pattern")]
    HighlightsUpdated {
        generation: u64,
        highlights: Vec<(u16, HighlightKind)>,
    },
    #[cfg(feature = "pattern")]
    MatchCountsUpdated {
        generation: u64,
        counts: RuleMatchCounts,
    },
    #[cfg(feature = "solver")]
    ProbabilitiesUpdated {
        generation: u64,
        cells: Vec<(u16, CellProbability)>,
        outside: Option<CellProbability>,
        contradiction: bool,
    },
    Idle {
        completed_request_id: u64,
    },
}

impl EngineEvent {
    pub(crate) const fn generation(&self) -> Option<u64> {
        match self {
            Self::BoardReset { generation, .. } | Self::BoardDelta { generation, .. } => Some(*generation),
            #[cfg(feature = "pattern")]
            Self::HighlightsUpdated { generation, .. } | Self::MatchCountsUpdated { generation, .. } => {
                Some(*generation)
            }
            #[cfg(feature = "solver")]
            Self::ProbabilitiesUpdated { generation, .. } => Some(*generation),
            Self::Idle { .. } => None,
        }
    }
}

/// Paired UI endpoints for the spawned engine worker thread
pub(crate) struct EngineHandle {
    pub(crate) cmd_tx: kanal::AsyncSender<EngineRequest>,
    pub(crate) evt_rx: kanal::AsyncReceiver<EngineEvent>,
}

/// Spawns the engine worker on GPUI's background executor and returns its async `kanal` endpoints
///
/// On native and cross-origin-isolated WebAssembly builds this runs off the main thread; when
/// browser threading APIs are unavailable, GPUI's web dispatcher transparently falls back to
/// single-threaded scheduling without panicking
pub(crate) fn spawn_engine_on(executor: &BackgroundExecutor) -> (EngineHandle, Task<()>) {
    let (cmd_tx, cmd_rx) = kanal::unbounded_async();
    let (evt_tx, evt_rx) = kanal::unbounded_async();

    let task = executor.spawn(async move {
        EngineWorker::new(evt_tx).run_async(&cmd_rx).await;
    });

    (EngineHandle { cmd_tx, evt_rx }, task)
}

/// Spawns a dedicated OS thread running the engine worker for headless unit tests
#[cfg(test)]
pub(crate) fn spawn_engine() -> EngineHandle {
    let (cmd_tx, cmd_rx) = kanal::unbounded_async();
    let (evt_tx, evt_rx) = kanal::unbounded_async();

    std::thread::Builder::new()
        .name(String::from("minysweeper-engine"))
        .spawn(move || {
            let sync_rx = cmd_rx.to_sync();
            EngineWorker::new(evt_tx).run_blocking(&sync_rx);
        })
        .expect("Failed to spawn Minysweeper engine thread");

    EngineHandle { cmd_tx, evt_rx }
}

#[cfg(feature = "pattern")]
struct CompiledUserRule {
    id: usize,
    rule: PatternRule,
    auto: bool,
    highlight: bool,
}

#[derive(Default, Clone, Copy)]
struct DirtyFlags(u8);

impl DirtyFlags {
    const BOARD: u8 = 1 << 0;
    #[cfg(feature = "pattern")]
    const HIGHLIGHTS: u8 = 1 << 1;
    #[cfg(feature = "pattern")]
    const COUNTS: u8 = 1 << 2;
    #[cfg(feature = "solver")]
    const PROBS: u8 = 1 << 3;

    const fn has(self, mask: u8) -> bool {
        (self.0 & mask) != 0
    }

    fn set(&mut self, mask: u8) {
        self.0 |= mask;
    }

    fn mark_board_changed(&mut self) {
        self.set(Self::BOARD);
        #[cfg(feature = "pattern")]
        self.set(Self::HIGHLIGHTS | Self::COUNTS);
        #[cfg(feature = "solver")]
        self.set(Self::PROBS);
    }

    fn clear_all(&mut self) {
        self.0 = 0;
    }
}

struct EngineWorker {
    evt_tx: kanal::AsyncSender<EngineEvent>,
    generation: u64,
    board: Option<Board>,
    last_visible: Box<[TileVisual]>,
    notice: Option<String>,
    #[cfg(feature = "solver")]
    show_probabilities: bool,
    #[cfg(feature = "solver")]
    auto_solve_certain: bool,
    #[cfg(feature = "pattern")]
    builtins: BuiltinSettings,
    #[cfg(feature = "pattern")]
    user_rules: Vec<CompiledUserRule>,
    #[cfg(feature = "pattern")]
    editor_preview: Option<PatternRule>,
    #[cfg(feature = "pattern")]
    highlight_scratch: Box<[HighlightKind; MAX_BOARD_CELLS]>,
}

impl EngineWorker {
    fn new(evt_tx: kanal::AsyncSender<EngineEvent>) -> Self {
        #[cfg(feature = "pattern")]
        let user_rules = standard_patterns()
            .into_iter()
            .enumerate()
            .map(|(index, rule)| CompiledUserRule {
                id: index + 1,
                rule,
                auto: false,
                highlight: false,
            })
            .collect();

        Self {
            evt_tx,
            generation: 0,
            board: None,
            last_visible: Box::new([]),
            notice: None,
            #[cfg(feature = "solver")]
            show_probabilities: false,
            #[cfg(feature = "solver")]
            auto_solve_certain: false,
            #[cfg(feature = "pattern")]
            builtins: BuiltinSettings::default(),
            #[cfg(feature = "pattern")]
            user_rules,
            #[cfg(feature = "pattern")]
            editor_preview: None,
            #[cfg(feature = "pattern")]
            highlight_scratch: Box::new([HighlightKind::None; MAX_BOARD_CELLS]),
        }
    }

    async fn run_async(mut self, cmd_rx: &kanal::AsyncReceiver<EngineRequest>) {
        while let Ok(first) = cmd_rx.recv().await {
            self.process_batch(first, || cmd_rx.try_recv().ok().flatten());
        }
    }

    #[cfg(test)]
    fn run_blocking(mut self, cmd_rx: &kanal::Receiver<EngineRequest>) {
        while let Ok(first) = cmd_rx.recv() {
            self.process_batch(first, || cmd_rx.try_recv().ok().flatten());
        }
    }

    fn process_batch(&mut self, first: EngineRequest, mut try_recv: impl FnMut() -> Option<EngineRequest>) {
        let mut flags = DirtyFlags::default();
        let mut last_request_id = first.id;
        self.handle_command(first.command, &mut flags);

        while let Some(next) = try_recv() {
            last_request_id = next.id;
            self.handle_command(next.command, &mut flags);
        }

        // Publish tile deltas before heavier pattern highlight and solver passes
        if flags.has(DirtyFlags::BOARD) {
            self.flush_board_delta();
        }
        #[cfg(feature = "pattern")]
        if flags.has(DirtyFlags::HIGHLIGHTS) {
            self.flush_highlights();
        }
        #[cfg(feature = "pattern")]
        if flags.has(DirtyFlags::COUNTS) {
            self.flush_counts();
        }
        #[cfg(feature = "solver")]
        if flags.has(DirtyFlags::PROBS) {
            self.flush_probabilities();
        }
        let _ = self.evt_tx.try_send(EngineEvent::Idle {
            completed_request_id: last_request_id,
        });
    }

    #[cfg_attr(
        not(any(test, feature = "pattern")),
        allow(clippy::needless_pass_by_value, reason = "pattern and test variants own heap values")
    )]
    fn handle_command(&mut self, command: EngineCommand, flags: &mut DirtyFlags) {
        match command {
            EngineCommand::StartGame {
                generation,
                dimensions,
                mine_count,
            } => {
                self.generation = generation;
                self.notice = None;
                let board = Board::builder().dimensions(dimensions).mine_count(mine_count).build();
                self.reset_with_board(generation, board, flags, false);
            }
            EngineCommand::ReturnToMenu { generation } => {
                self.generation = generation;
                self.board = None;
                self.last_visible = Box::new([]);
                self.notice = None;
                flags.clear_all();
            }
            EngineCommand::Reveal { generation, coord } if generation == self.generation => {
                if self.apply_reveal(coord) {
                    flags.mark_board_changed();
                }
            }
            EngineCommand::CycleMark { generation, coord } if generation == self.generation => {
                if self.apply_cycle_mark(coord) {
                    flags.mark_board_changed();
                }
            }
            EngineCommand::Chord { generation, coord } if generation == self.generation => {
                if self.apply_chord(coord) {
                    flags.mark_board_changed();
                }
            }
            EngineCommand::FlagChord { generation, coord } if generation == self.generation => {
                if self.apply_flag_chord(coord) {
                    flags.mark_board_changed();
                }
            }
            #[cfg(feature = "solver")]
            EngineCommand::SetProbabilitiesEnabled(enabled) => {
                self.show_probabilities = enabled;
                if self.board.is_some() {
                    if enabled && self.auto_solve_certain && self.run_auto_passes() {
                        flags.mark_board_changed();
                    } else {
                        flags.set(DirtyFlags::PROBS);
                    }
                }
            }
            #[cfg(feature = "solver")]
            EngineCommand::SetAutoSolveCertain(enabled) => {
                let turned_on = !self.auto_solve_certain && enabled;
                self.auto_solve_certain = enabled;
                if self.board.is_some() && turned_on && self.show_probabilities && self.run_auto_passes() {
                    flags.mark_board_changed();
                }
            }
            #[cfg(test)]
            EngineCommand::LoadBoard { generation, board } => {
                self.generation = generation;
                self.notice = None;
                self.reset_with_board(generation, *board, flags, true);
            }
            EngineCommand::Reveal { .. }
            | EngineCommand::CycleMark { .. }
            | EngineCommand::Chord { .. }
            | EngineCommand::FlagChord { .. } => {}
            #[cfg(feature = "pattern")]
            other => self.handle_pattern_command(other, flags),
        }
    }

    #[cfg(feature = "pattern")]
    fn handle_pattern_command(&mut self, command: EngineCommand, flags: &mut DirtyFlags) {
        match command {
            EngineCommand::SetBuiltinRule { rule, auto, highlight } => {
                self.handle_set_builtin(rule, auto, highlight, flags);
            }
            EngineCommand::RunBuiltinRule { generation, rule } if generation == self.generation => {
                if self.apply_builtin_once(rule) {
                    flags.mark_board_changed();
                }
            }
            EngineCommand::SetEditorPreview(draft) => {
                self.editor_preview = draft.and_then(|boxed| boxed.build_rule("Preview"));
                if self.board.is_some() {
                    flags.set(DirtyFlags::HIGHLIGHTS);
                }
            }
            EngineCommand::AddUserRule { id, name, draft } => {
                if let Some(rule) = draft.build_rule(name) {
                    self.user_rules.push(CompiledUserRule {
                        id,
                        rule,
                        auto: true,
                        highlight: true,
                    });
                    if self.board.is_some() {
                        flags.set(DirtyFlags::HIGHLIGHTS | DirtyFlags::COUNTS);
                        let had_notice = self.notice.is_some();
                        if self.run_auto_passes() {
                            flags.mark_board_changed();
                        } else if had_notice && self.notice.is_none() {
                            flags.set(DirtyFlags::BOARD);
                        }
                    }
                }
            }
            EngineCommand::SetUserRule { id, auto, highlight } => {
                self.handle_set_user_rule(id, auto, highlight, flags);
            }
            EngineCommand::RunUserRule { generation, id } if generation == self.generation => {
                if self.apply_user_rule_once(id) {
                    flags.mark_board_changed();
                }
            }
            EngineCommand::RemoveUserRule { id } => {
                let before = self.user_rules.len();
                self.user_rules.retain(|entry| entry.id != id);
                if self.user_rules.len() != before && self.board.is_some() {
                    flags.set(DirtyFlags::HIGHLIGHTS | DirtyFlags::COUNTS);
                    if self.notice.take().is_some() {
                        flags.set(DirtyFlags::BOARD);
                    }
                }
            }
            _ => {}
        }
    }

    fn reset_with_board(&mut self, generation: u64, board: Board, flags: &mut DirtyFlags, emit_delta: bool) {
        let dimensions = board.dimensions();
        let mine_count = board.mine_count();
        let status = board.status();
        self.last_visible = vec![TileVisual::Unrevealed; usize::from(dimensions.cell_count())].into_boxed_slice();
        self.board = Some(board);

        let _ = self.evt_tx.try_send(EngineEvent::BoardReset {
            generation,
            dimensions,
            mine_count,
            status,
        });

        flags.clear_all();
        if emit_delta {
            flags.set(DirtyFlags::BOARD);
        }
        #[cfg(feature = "pattern")]
        flags.set(DirtyFlags::HIGHLIGHTS | DirtyFlags::COUNTS);
        #[cfg(feature = "solver")]
        if self.show_probabilities {
            flags.set(DirtyFlags::PROBS);
        }
    }

    fn apply_reveal(&mut self, coord: Coord) -> bool {
        let Some(board) = &mut self.board else {
            return false;
        };
        if !matches!(board.status(), GameStatus::Playing { .. }) {
            return false;
        }

        #[cfg(feature = "pattern")]
        let mutated = matches!(board.apply(coord, CellAction::Reveal), Ok(StepOutcome::Updated { .. }));

        #[cfg(not(feature = "pattern"))]
        let mutated = board.flood_fill(coord).unwrap_or(0) > 0;

        #[cfg(any(feature = "pattern", feature = "solver"))]
        if mutated {
            let _ = self.run_auto_passes();
        }

        mutated
    }

    fn apply_cycle_mark(&mut self, coord: Coord) -> bool {
        let Some(board) = &mut self.board else {
            return false;
        };
        if !matches!(board.status(), GameStatus::Playing { .. }) {
            return false;
        }
        let updated = matches!(
            board.apply(coord, CellAction::CycleMark),
            Ok(StepOutcome::Updated { .. })
        );
        #[cfg(any(feature = "pattern", feature = "solver"))]
        if updated {
            let _ = self.run_auto_passes();
        }
        updated
    }

    fn apply_chord(&mut self, coord: Coord) -> bool {
        let Some(board) = &mut self.board else {
            return false;
        };
        if !matches!(board.status(), GameStatus::Playing { .. }) {
            return false;
        }

        #[cfg(not(feature = "pattern"))]
        let neighbors: [Option<Coord>; 8] = {
            let mut list = [None; 8];
            for (slot, neighbor) in list.iter_mut().zip(board.neighbors(coord)) {
                *slot = Some(neighbor);
            }
            list
        };

        let Ok(revealed) = board.chord(coord) else {
            return false;
        };
        if revealed == 0 {
            return false;
        }

        #[cfg(not(feature = "pattern"))]
        for neighbor in neighbors.into_iter().flatten() {
            if matches!(
                board.player_cell(neighbor),
                Ok(PlayerCell::Revealed { adjacent_mines }) if adjacent_mines.into_inner() == 0
            ) {
                let _ = board.flood_fill(neighbor);
            }
        }

        #[cfg(any(feature = "pattern", feature = "solver"))]
        let _ = self.run_auto_passes();

        true
    }

    fn apply_flag_chord(&mut self, coord: Coord) -> bool {
        let Some(board) = &mut self.board else {
            return false;
        };
        if !matches!(board.status(), GameStatus::Playing { .. }) {
            return false;
        }
        let Ok(flagged) = board.flag_chord(coord) else {
            return false;
        };
        #[cfg(any(feature = "pattern", feature = "solver"))]
        if flagged > 0 {
            let _ = self.run_auto_passes();
        }
        flagged > 0
    }

    #[cfg(feature = "pattern")]
    fn handle_set_builtin(&mut self, rule: BuiltinRule, auto: bool, highlight: bool, flags: &mut DirtyFlags) {
        let slot = self.builtins.get_mut(rule);
        let auto_turned_on = !slot.auto && auto;
        let highlight_changed = slot.highlight != highlight;
        slot.auto = auto;
        slot.highlight = highlight;

        if self.board.is_some() {
            let had_notice = self.notice.is_some();
            if auto_turned_on && self.run_auto_passes() {
                flags.mark_board_changed();
            } else {
                if !auto && self.notice.take().is_some() || had_notice && self.notice.is_none() {
                    flags.set(DirtyFlags::BOARD);
                }
                if highlight_changed {
                    flags.set(DirtyFlags::HIGHLIGHTS);
                }
            }
        }
    }

    #[cfg(feature = "pattern")]
    fn handle_set_user_rule(&mut self, id: usize, auto: bool, highlight: bool, flags: &mut DirtyFlags) {
        let Some(entry) = self.user_rules.iter_mut().find(|entry| entry.id == id) else {
            return;
        };
        let auto_turned_on = !entry.auto && auto;
        let highlight_changed = entry.highlight != highlight;
        entry.auto = auto;
        entry.highlight = highlight;

        if self.board.is_some() {
            let had_notice = self.notice.is_some();
            if auto_turned_on && self.run_auto_passes() {
                flags.mark_board_changed();
            } else {
                if !auto && self.notice.take().is_some() || had_notice && self.notice.is_none() {
                    flags.set(DirtyFlags::BOARD);
                }
                if highlight_changed {
                    flags.set(DirtyFlags::HIGHLIGHTS);
                }
            }
        }
    }

    #[cfg(feature = "pattern")]
    fn apply_builtin_once(&mut self, rule: BuiltinRule) -> bool {
        let Some(board) = &mut self.board else {
            return false;
        };
        if !matches!(board.status(), GameStatus::Playing { .. }) {
            return false;
        }
        let applied = rule.apply_once(board);
        if applied == 0 {
            return false;
        }
        let _ = self.run_auto_passes();
        true
    }

    #[cfg(feature = "pattern")]
    fn apply_user_rule_once(&mut self, id: usize) -> bool {
        let (Some(board), Some(entry)) = (&mut self.board, self.user_rules.iter().find(|entry| entry.id == id)) else {
            return false;
        };
        if !matches!(board.status(), GameStatus::Playing { .. }) {
            return false;
        }
        let applied = entry.rule.apply_once(board);
        if applied == 0 {
            return false;
        }
        let _ = self.run_auto_passes();
        true
    }

    #[cfg(any(feature = "pattern", feature = "solver"))]
    fn run_auto_passes(&mut self) -> bool {
        self.notice = None;
        let mut any_changed = false;
        let mut mark_only_passes = 0usize;

        loop {
            let Some(board) = &self.board else {
                return any_changed;
            };
            let GameStatus::Playing {
                remaining_safe_tiles: safe_before,
                ..
            } = board.status()
            else {
                return any_changed;
            };

            #[cfg(feature = "pattern")]
            #[cfg_attr(not(feature = "solver"), allow(unused_mut, reason = "mutated by solver pass"))]
            let mut pass_changed = self.apply_auto_pattern_rules_once();
            #[cfg(not(feature = "pattern"))]
            let mut pass_changed = false;

            #[cfg(feature = "solver")]
            if !pass_changed && self.show_probabilities && self.auto_solve_certain {
                pass_changed = self.apply_certain_solver_moves_once();
            }

            if !pass_changed {
                return any_changed;
            }
            any_changed = true;

            let safe_after = match self.board.as_ref().map(Board::status) {
                Some(GameStatus::Playing {
                    remaining_safe_tiles, ..
                }) => remaining_safe_tiles,
                _ => 0,
            };

            if safe_after < safe_before {
                mark_only_passes = 0;
            } else {
                mark_only_passes += 1;
                if mark_only_passes >= MAX_MARK_ONLY_PASSES {
                    self.notice = Some(String::from("Stopped auto-rules: conflicting mark loop detected"));
                    return true;
                }
            }
        }
    }

    #[cfg(feature = "pattern")]
    fn apply_auto_pattern_rules_once(&mut self) -> bool {
        let Some(board) = &mut self.board else {
            return false;
        };
        let mut total = 0usize;
        if self.builtins.flood.auto {
            total += BuiltinRule::FloodFill.apply_once(board);
        }
        if self.builtins.chord.auto {
            total += BuiltinRule::Chord.apply_once(board);
        }
        if self.builtins.flag_mines.auto {
            total += BuiltinRule::FlagClearMines.apply_once(board);
        }
        for entry in &self.user_rules {
            if entry.auto {
                total += entry.rule.apply_once(board);
            }
        }
        total > 0
    }

    #[cfg(feature = "solver")]
    fn apply_certain_solver_moves_once(&mut self) -> bool {
        let Some(board) = &mut self.board else {
            return false;
        };
        if !matches!(board.status(), GameStatus::Playing { .. }) {
            return false;
        }
        let Ok(map) = solve_probabilities(board) else {
            return false;
        };

        let mut to_flag = Vec::new();
        let mut to_reveal = Vec::new();

        for (&coord, &prob) in &map.frontier {
            if prob.is_certain_mine() {
                to_flag.push(coord);
            } else if prob.is_certain_safe() {
                to_reveal.push(coord);
            }
        }

        if let Some(outside_prob) = map.outside
            && (outside_prob.is_certain_mine() || outside_prob.is_certain_safe())
        {
            let flag_outside = outside_prob.is_certain_mine();
            for (coord, player) in board.player_cells() {
                if matches!(player, PlayerCell::Unrevealed | PlayerCell::Question) && !map.frontier.contains_key(&coord)
                {
                    if flag_outside {
                        to_flag.push(coord);
                    } else {
                        to_reveal.push(coord);
                    }
                }
            }
        }

        let mut mutated = false;
        for coord in to_flag {
            if matches!(
                board.apply(coord, CellAction::SetMark(CellMark::Flagged)),
                Ok(StepOutcome::Updated { .. })
            ) {
                mutated = true;
            }
        }
        for coord in to_reveal {
            if !matches!(board.status(), GameStatus::Playing { .. }) {
                break;
            }
            #[cfg(feature = "pattern")]
            let applied = matches!(board.apply(coord, CellAction::Reveal), Ok(StepOutcome::Updated { .. }));
            #[cfg(not(feature = "pattern"))]
            let applied = board.flood_fill(coord).unwrap_or(0) > 0;
            if applied {
                mutated = true;
            }
        }
        mutated
    }

    fn flush_board_delta(&mut self) {
        let Some(board) = &self.board else {
            return;
        };
        let status = board.status();
        let outcome = outcome_from_status(status);
        let width = board.dimensions().width();
        let mut changed_cells = Vec::new();

        for (coord, player) in board.player_cells() {
            let idx = coord.flat_index(width);
            let truth = if outcome.is_some() {
                board.true_cell(coord).unwrap_or(TrueCell::OutOfBounds)
            } else {
                TrueCell::OutOfBounds
            };
            let visual = TileVisual::from_board_cell(player, truth, outcome, coord);
            if self.last_visible[idx] != visual {
                self.last_visible[idx] = visual;
                changed_cells.push((u16::try_from(idx).expect("idx < 2500 fits in u16"), visual));
            }
        }

        let _ = self.evt_tx.try_send(EngineEvent::BoardDelta {
            generation: self.generation,
            status,
            outcome,
            notice: self.notice.clone(),
            changed_cells,
        });
    }

    #[cfg(feature = "pattern")]
    fn flush_highlights(&mut self) {
        let Some(board) = &self.board else {
            return;
        };
        if !matches!(board.status(), GameStatus::Playing { .. }) {
            let _ = self.evt_tx.try_send(EngineEvent::HighlightsUpdated {
                generation: self.generation,
                highlights: Vec::new(),
            });
            return;
        }

        let any_enabled = self.builtins.flood.highlight
            || self.builtins.chord.highlight
            || self.builtins.flag_mines.highlight
            || self.editor_preview.is_some()
            || self.user_rules.iter().any(|entry| entry.highlight);

        if !any_enabled {
            let _ = self.evt_tx.try_send(EngineEvent::HighlightsUpdated {
                generation: self.generation,
                highlights: Vec::new(),
            });
            return;
        }

        let dims = board.dimensions();
        let total = usize::from(dims.cell_count());
        let width = usize::from(dims.width().into_inner());
        let scratch = &mut self.highlight_scratch[..total];
        scratch.fill(HighlightKind::None);

        if self.builtins.flood.highlight {
            record_highlight_matches(scratch, width, &BuiltinRule::FloodFill.matches(board));
        }
        if self.builtins.chord.highlight {
            record_highlight_matches(scratch, width, &BuiltinRule::Chord.matches(board));
        }
        if self.builtins.flag_mines.highlight {
            record_highlight_matches(scratch, width, &BuiltinRule::FlagClearMines.matches(board));
        }
        for entry in &self.user_rules {
            if entry.highlight {
                record_highlight_matches(scratch, width, &entry.rule.matches(board));
            }
        }
        if let Some(preview_rule) = &self.editor_preview {
            record_highlight_matches(scratch, width, &preview_rule.preview_matches(board));
        }

        let highlights = scratch
            .iter()
            .enumerate()
            .filter(|&(_, &kind)| kind != HighlightKind::None)
            .map(|(idx, &kind)| (u16::try_from(idx).expect("idx < 2500"), kind))
            .collect();

        let _ = self.evt_tx.try_send(EngineEvent::HighlightsUpdated {
            generation: self.generation,
            highlights,
        });
    }

    #[cfg(feature = "pattern")]
    fn flush_counts(&mut self) {
        let counts = match &self.board {
            Some(board) if matches!(board.status(), GameStatus::Playing { .. }) => {
                let BuiltinMatchCounts {
                    flood_fill,
                    chord,
                    flag_clear_mines,
                } = BuiltinRule::match_counts(board);
                RuleMatchCounts {
                    flood: flood_fill,
                    chord,
                    flag_mines: flag_clear_mines,
                    user: self
                        .user_rules
                        .iter()
                        .map(|entry| (entry.id, entry.rule.match_count(board)))
                        .collect(),
                }
            }
            _ => RuleMatchCounts::default(),
        };

        let _ = self.evt_tx.try_send(EngineEvent::MatchCountsUpdated {
            generation: self.generation,
            counts,
        });
    }

    #[cfg(feature = "solver")]
    fn flush_probabilities(&mut self) {
        let (cells, outside, contradiction) = match &self.board {
            Some(board) if self.show_probabilities && matches!(board.status(), GameStatus::Playing { .. }) => {
                let width = board.dimensions().width();
                if let Ok(map) = solve_probabilities(board) {
                    let sparse = map
                        .frontier
                        .into_iter()
                        .map(|(coord, prob)| (u16::try_from(coord.flat_index(width)).expect("idx < 2500"), prob))
                        .collect();
                    (sparse, map.outside, false)
                } else {
                    (Vec::new(), None, true)
                }
            }
            _ => (Vec::new(), None, false),
        };

        let _ = self.evt_tx.try_send(EngineEvent::ProbabilitiesUpdated {
            generation: self.generation,
            cells,
            outside,
            contradiction,
        });
    }
}

const fn outcome_from_status(status: GameStatus) -> Option<GameOutcome> {
    match status {
        GameStatus::Playing { .. } => None,
        GameStatus::Won => Some(GameOutcome::Won),
        GameStatus::Lost { exploded_at } => Some(GameOutcome::Lost { exploded_at }),
    }
}

#[cfg(feature = "pattern")]
fn record_highlight_matches(cells: &mut [HighlightKind], width: usize, matches: &[RuleMatch]) {
    for rule_match in matches {
        for &coord in &rule_match.matched_cells {
            let idx = usize::from(coord.y().into_inner()) * width + usize::from(coord.x().into_inner());
            if let Some(slot) = cells.get_mut(idx)
                && *slot == HighlightKind::None
            {
                *slot = HighlightKind::Matched;
            }
        }
        for &(coord, action) in &rule_match.actions {
            let idx = usize::from(coord.y().into_inner()) * width + usize::from(coord.x().into_inner());
            if let Some(slot) = cells.get_mut(idx) {
                *slot = match action {
                    CellAction::Reveal => HighlightKind::Reveal,
                    CellAction::SetMark(CellMark::Flagged) => HighlightKind::Flag,
                    CellAction::SetMark(CellMark::Question) => HighlightKind::Question,
                    CellAction::SetMark(CellMark::Unmarked) | CellAction::CycleMark => HighlightKind::Unmark,
                };
            }
        }
    }
}
