//! UI state machine, async `kanal` command/event dispatch, and display caches

#[cfg(feature = "solver")]
use minysweeper_lib::board::Dimensions;
use minysweeper_lib::board::{BoardHeight, BoardWidth, Coord};
#[cfg(feature = "pattern")]
use minysweeper_lib::pattern::{BuiltinRule, PatternDim};
#[cfg(feature = "solver")]
use minysweeper_lib::solver::CellProbability;

#[cfg(test)]
use crate::engine::spawn_engine;
#[cfg(feature = "pattern")]
use crate::patterns::{
    BuiltinSettings, HighlightGrid, PatternEditor, RuleMatchCounts, UserRuleSummary, next_rule_action,
    standard_rule_summaries,
};
use crate::{
    engine::{BoardView, EngineCommand, EngineEvent, EngineHandle, EngineRequest},
    setup::{GameSetup, Preset},
};

/// Top-level screen state held on the UI thread
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Screen {
    Menu,
    Game(BoardView),
}

/// Primary click/tap action mode on the game board (enables flagging on touchscreens)
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum TapMode {
    #[default]
    Reveal,
    Flag,
}

impl TapMode {
    pub(crate) const fn toggled(self) -> Self {
        match self {
            Self::Reveal => Self::Flag,
            Self::Flag => Self::Reveal,
        }
    }
}

/// Primary tap action inside the pattern editor grid (enables editing actions on touchscreens)
#[cfg(feature = "pattern")]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum EditorTapMode {
    #[default]
    Predicate,
    Action,
}

/// Flat O(1) probability cache for the active board
#[cfg(feature = "solver")]
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct ProbabilityGrid {
    width: usize,
    cells: Box<[Option<CellProbability>]>,
    pub(crate) outside: Option<CellProbability>,
    pub(crate) contradiction: bool,
}

#[cfg(feature = "solver")]
impl ProbabilityGrid {
    pub(crate) fn clear(&mut self) {
        self.cells.fill(None);
        self.outside = None;
        self.contradiction = false;
    }

    pub(crate) fn get_index(&self, index: usize) -> Option<CellProbability> {
        self.cells.get(index).copied().flatten()
    }

    pub(crate) fn apply_sparse(
        &mut self,
        dimensions: Dimensions,
        entries: &[(u16, CellProbability)],
        outside: Option<CellProbability>,
        contradiction: bool,
    ) {
        let width_dim = dimensions.width();
        let total = usize::from(dimensions.cell_count());
        if self.cells.len() == total {
            self.cells.fill(None);
        } else {
            self.cells = vec![None; total].into_boxed_slice();
        }
        self.width = usize::from(width_dim.into_inner());
        for &(index, prob) in entries {
            if let Some(slot) = self.cells.get_mut(usize::from(index)) {
                *slot = Some(prob);
            }
        }
        self.outside = outside;
        self.contradiction = contradiction;
    }
}

/// Root UI state communicating asynchronously with the background engine thread
#[derive(Debug)]
pub(crate) struct Minysweeper {
    pub(crate) engine_tx: kanal::AsyncSender<EngineRequest>,
    pub(crate) engine_rx: kanal::AsyncReceiver<EngineEvent>,
    pub(crate) generation: u64,
    pub(crate) next_request_id: u64,
    pub(crate) completed_request_id: u64,
    pub(crate) setup: GameSetup,
    pub(crate) screen: Screen,
    pub(crate) tap_mode: TapMode,
    pub(crate) notice: Option<String>,
    #[cfg(feature = "pattern")]
    pub(crate) builtins: BuiltinSettings,
    #[cfg(feature = "pattern")]
    pub(crate) user_rules: Vec<UserRuleSummary>,
    #[cfg(feature = "pattern")]
    pub(crate) editor: PatternEditor,
    #[cfg(feature = "pattern")]
    pub(crate) editor_tap_mode: EditorTapMode,
    #[cfg(feature = "pattern")]
    pub(crate) next_rule_id: usize,
    #[cfg(feature = "pattern")]
    pub(crate) next_custom_rule_number: usize,
    #[cfg(feature = "pattern")]
    pub(crate) show_patterns: bool,
    #[cfg(feature = "pattern")]
    pub(crate) cached_highlights: HighlightGrid,
    #[cfg(feature = "pattern")]
    pub(crate) cached_match_counts: RuleMatchCounts,
    #[cfg(feature = "solver")]
    pub(crate) show_probabilities: bool,
    #[cfg(feature = "solver")]
    pub(crate) auto_solve_certain: bool,
    #[cfg(feature = "solver")]
    pub(crate) cached_probabilities: ProbabilityGrid,
}

/// Keyboard shortcuts mapped from uncaptured key-press events
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Shortcut {
    Confirm,
    Back,
    Restart,
    ToggleTapMode,
    #[cfg(feature = "solver")]
    ToggleProbabilities,
    #[cfg(feature = "pattern")]
    ToggleSidebar,
}

/// UI interaction, configuration, and asynchronous engine-event messages
#[derive(Debug, Clone)]
pub(crate) enum Message {
    SetWidth(u8),
    SetHeight(u8),
    SetMines(u16),
    ApplyPreset(Preset),
    StartGame,
    ReturnToMenu,
    SetTapMode(TapMode),
    Reveal(Coord),
    CycleMark(Coord),
    ChordTile(Coord),
    FlagChordTile(Coord),
    KeyShortcut(Shortcut),
    #[cfg(feature = "solver")]
    ToggleProbabilities(bool),
    #[cfg(feature = "solver")]
    ToggleAutoSolveCertain(bool),
    #[cfg(feature = "pattern")]
    SetBuiltinAuto {
        rule: BuiltinRule,
        enabled: bool,
    },
    #[cfg(feature = "pattern")]
    SetBuiltinHighlight {
        rule: BuiltinRule,
        enabled: bool,
    },
    #[cfg(feature = "pattern")]
    RunBuiltin(BuiltinRule),
    #[cfg(feature = "pattern")]
    TogglePatternsSidebar,
    #[cfg(feature = "pattern")]
    SetEditorTapMode(EditorTapMode),
    #[cfg(feature = "pattern")]
    SetEditorWidth(u8),
    #[cfg(feature = "pattern")]
    SetEditorHeight(u8),
    #[cfg(feature = "pattern")]
    ToggleEditorPreview(bool),
    #[cfg(feature = "pattern")]
    ClearEditor,
    #[cfg(feature = "pattern")]
    CycleEditorPredicate {
        x: usize,
        y: usize,
    },
    #[cfg(feature = "pattern")]
    CycleEditorAction {
        x: usize,
        y: usize,
    },
    #[cfg(feature = "pattern")]
    AddUserRule,
    #[cfg(feature = "pattern")]
    ToggleUserRuleAuto {
        id: usize,
        enabled: bool,
    },
    #[cfg(feature = "pattern")]
    ToggleUserRuleHighlight {
        id: usize,
        enabled: bool,
    },
    #[cfg(feature = "pattern")]
    RunUserRule(usize),
    #[cfg(feature = "pattern")]
    RemoveUserRule(usize),
    Engine(EngineEvent),
}

impl Minysweeper {
    #[cfg(test)]
    pub(crate) fn boot() -> Self {
        Self::with_engine(spawn_engine())
    }

    pub(crate) fn with_engine(engine: EngineHandle) -> Self {
        #[cfg(feature = "pattern")]
        let user_rules = standard_rule_summaries();
        #[cfg(feature = "pattern")]
        let next_rule_id = user_rules.len() + 1;

        Self {
            engine_tx: engine.cmd_tx,
            engine_rx: engine.evt_rx,
            generation: 0,
            next_request_id: 0,
            completed_request_id: 0,
            setup: GameSetup::default(),
            screen: Screen::Menu,
            tap_mode: TapMode::default(),
            notice: None,
            #[cfg(feature = "pattern")]
            builtins: BuiltinSettings::default(),
            #[cfg(feature = "pattern")]
            user_rules,
            #[cfg(feature = "pattern")]
            editor: PatternEditor::default(),
            #[cfg(feature = "pattern")]
            editor_tap_mode: EditorTapMode::default(),
            #[cfg(feature = "pattern")]
            next_rule_id,
            #[cfg(feature = "pattern")]
            next_custom_rule_number: 1,
            #[cfg(feature = "pattern")]
            show_patterns: true,
            #[cfg(feature = "pattern")]
            cached_highlights: HighlightGrid::default(),
            #[cfg(feature = "pattern")]
            cached_match_counts: RuleMatchCounts::default(),
            #[cfg(feature = "solver")]
            show_probabilities: false,
            #[cfg(feature = "solver")]
            auto_solve_certain: false,
            #[cfg(feature = "solver")]
            cached_probabilities: ProbabilityGrid::default(),
        }
    }

    pub(crate) fn update(&mut self, message: Message) {
        match message {
            Message::SetWidth(width) => {
                if let Ok(width) = BoardWidth::try_new(width) {
                    self.setup.width = width;
                    self.setup.clamp_mines();
                }
            }
            Message::SetHeight(height) => {
                if let Ok(height) = BoardHeight::try_new(height) {
                    self.setup.height = height;
                    self.setup.clamp_mines();
                }
            }
            Message::SetMines(mines) => {
                self.setup.mine_count = mines.min(self.setup.max_mines());
            }
            Message::ApplyPreset(preset) => {
                self.setup.apply_preset(preset);
            }
            Message::StartGame => self.start_game(),
            Message::ReturnToMenu => self.return_to_menu(),
            Message::SetTapMode(mode) => self.tap_mode = mode,
            Message::Reveal(coord) => self.handle_reveal(coord),
            Message::CycleMark(coord) => self.handle_cycle_mark(coord),
            Message::ChordTile(coord) => self.handle_chord(coord),
            Message::FlagChordTile(coord) => self.handle_flag_chord(coord),
            Message::KeyShortcut(shortcut) => self.handle_shortcut(shortcut),
            #[cfg(feature = "solver")]
            Message::ToggleProbabilities(enabled) => self.set_probabilities_enabled(enabled),
            #[cfg(feature = "solver")]
            Message::ToggleAutoSolveCertain(enabled) => self.set_auto_solve_certain(enabled),
            Message::Engine(event) => self.handle_engine_event(event),
            #[cfg(feature = "pattern")]
            other => self.update_pattern_message(other),
        }
    }

    pub(crate) const fn is_engine_busy(&self) -> bool {
        self.completed_request_id < self.next_request_id
    }

    fn send(&mut self, command: EngineCommand) {
        self.next_request_id += 1;
        let _ = self.engine_tx.try_send(EngineRequest {
            id: self.next_request_id,
            command,
        });
    }

    fn handle_shortcut(&mut self, shortcut: Shortcut) {
        match shortcut {
            Shortcut::Confirm => {
                if matches!(self.screen, Screen::Menu) {
                    self.start_game();
                }
            }
            Shortcut::Back => {
                if matches!(self.screen, Screen::Game(_)) {
                    self.return_to_menu();
                }
            }
            Shortcut::Restart => {
                if matches!(self.screen, Screen::Game(_)) {
                    self.start_game();
                }
            }
            Shortcut::ToggleTapMode => {
                if matches!(self.screen, Screen::Game(_)) {
                    self.tap_mode = self.tap_mode.toggled();
                }
            }
            #[cfg(feature = "solver")]
            Shortcut::ToggleProbabilities => {
                if matches!(self.screen, Screen::Game(_)) {
                    self.set_probabilities_enabled(!self.show_probabilities);
                }
            }
            #[cfg(feature = "pattern")]
            Shortcut::ToggleSidebar => {
                if matches!(self.screen, Screen::Game(_)) {
                    self.show_patterns = !self.show_patterns;
                }
            }
        }
    }

    #[cfg(feature = "solver")]
    fn set_probabilities_enabled(&mut self, enabled: bool) {
        self.show_probabilities = enabled;
        if !enabled {
            self.cached_probabilities.clear();
        }
        self.send(EngineCommand::SetProbabilitiesEnabled(enabled));
    }

    #[cfg(feature = "solver")]
    fn set_auto_solve_certain(&mut self, enabled: bool) {
        self.auto_solve_certain = enabled;
        self.send(EngineCommand::SetAutoSolveCertain(enabled));
    }

    fn start_game(&mut self) {
        self.generation += 1;
        self.notice = None;
        let dimensions = self.setup.dimensions();
        let mine_count = self.setup.mine_count;
        self.screen = Screen::Game(BoardView::new_unrevealed(dimensions, mine_count));
        self.clear_overlay_caches();
        self.send(EngineCommand::StartGame {
            generation: self.generation,
            dimensions,
            mine_count,
        });
    }

    fn return_to_menu(&mut self) {
        self.generation += 1;
        self.notice = None;
        self.screen = Screen::Menu;
        self.clear_overlay_caches();
        self.send(EngineCommand::ReturnToMenu {
            generation: self.generation,
        });
    }

    fn handle_reveal(&mut self, coord: Coord) {
        let Screen::Game(board) = &self.screen else {
            return;
        };
        if board.outcome.is_some() || !board.get(coord).is_clickable() {
            return;
        }
        self.send(EngineCommand::Reveal {
            generation: self.generation,
            coord,
        });
    }

    fn handle_cycle_mark(&mut self, coord: Coord) {
        let Screen::Game(board) = &self.screen else {
            return;
        };
        if board.outcome.is_some() || !board.get(coord).is_markable() {
            return;
        }
        self.send(EngineCommand::CycleMark {
            generation: self.generation,
            coord,
        });
    }

    fn handle_chord(&mut self, coord: Coord) {
        if self.can_chord_clue(coord) {
            self.send(EngineCommand::Chord {
                generation: self.generation,
                coord,
            });
        }
    }

    fn handle_flag_chord(&mut self, coord: Coord) {
        if self.can_chord_clue(coord) {
            self.send(EngineCommand::FlagChord {
                generation: self.generation,
                coord,
            });
        }
    }

    fn can_chord_clue(&self, coord: Coord) -> bool {
        let Screen::Game(board) = &self.screen else {
            return false;
        };
        board.outcome.is_none() && matches!(board.get(coord).revealed_clue(), Some(1..=8))
    }

    fn handle_engine_event(&mut self, event: EngineEvent) {
        if let Some(generation) = event.generation()
            && generation != self.generation
        {
            return;
        }

        match event {
            EngineEvent::BoardReset {
                dimensions,
                mine_count,
                status,
                ..
            } => {
                let mut view = BoardView::new_unrevealed(dimensions, mine_count);
                view.status = status;
                self.screen = Screen::Game(view);
            }
            EngineEvent::BoardDelta {
                status,
                outcome,
                notice,
                changed_cells,
                ..
            } => {
                self.notice = notice;
                if let Screen::Game(board) = &mut self.screen {
                    board.apply_delta(status, outcome, &changed_cells);
                    if outcome.is_some() {
                        self.clear_overlay_caches();
                    }
                }
            }
            #[cfg(feature = "pattern")]
            EngineEvent::HighlightsUpdated { highlights, .. } => {
                if let Screen::Game(board) = &self.screen
                    && board.outcome.is_none()
                {
                    self.cached_highlights.apply_sparse(board.dimensions, &highlights);
                } else {
                    self.cached_highlights.clear();
                }
            }
            #[cfg(feature = "pattern")]
            EngineEvent::MatchCountsUpdated { counts, .. } => {
                if let Screen::Game(board) = &self.screen
                    && board.outcome.is_none()
                {
                    self.cached_match_counts = counts;
                } else {
                    self.cached_match_counts.clear();
                }
            }
            #[cfg(feature = "solver")]
            EngineEvent::ProbabilitiesUpdated {
                cells,
                outside,
                contradiction,
                ..
            } => {
                if let Screen::Game(board) = &self.screen
                    && board.outcome.is_none()
                    && self.show_probabilities
                {
                    self.cached_probabilities
                        .apply_sparse(board.dimensions, &cells, outside, contradiction);
                } else {
                    self.cached_probabilities.clear();
                }
            }
            EngineEvent::Idle { completed_request_id } => {
                self.completed_request_id = self.completed_request_id.max(completed_request_id);
            }
        }
    }

    #[cfg(feature = "pattern")]
    fn update_pattern_message(&mut self, message: Message) {
        match message {
            Message::SetBuiltinAuto { rule, enabled } => {
                let toggle = self.builtins.get_mut(rule);
                toggle.auto = enabled;
                let (auto, highlight) = (toggle.auto, toggle.highlight);
                self.send(EngineCommand::SetBuiltinRule { rule, auto, highlight });
            }
            Message::SetBuiltinHighlight { rule, enabled } => {
                let toggle = self.builtins.get_mut(rule);
                toggle.highlight = enabled;
                let (auto, highlight) = (toggle.auto, toggle.highlight);
                self.send(EngineCommand::SetBuiltinRule { rule, auto, highlight });
            }
            Message::RunBuiltin(rule) => {
                if matches!(&self.screen, Screen::Game(board) if board.outcome.is_none()) {
                    self.send(EngineCommand::RunBuiltinRule {
                        generation: self.generation,
                        rule,
                    });
                }
            }
            Message::TogglePatternsSidebar => self.show_patterns = !self.show_patterns,
            Message::SetEditorTapMode(mode) => self.editor_tap_mode = mode,
            Message::AddUserRule => self.handle_add_user_rule(),
            Message::ToggleUserRuleAuto { id, enabled } => {
                if let Some(entry) = self.user_rules.iter_mut().find(|entry| entry.id == id) {
                    entry.auto = enabled;
                    let (auto, highlight) = (entry.auto, entry.highlight);
                    self.send(EngineCommand::SetUserRule { id, auto, highlight });
                }
            }
            Message::ToggleUserRuleHighlight { id, enabled } => {
                if let Some(entry) = self.user_rules.iter_mut().find(|entry| entry.id == id) {
                    entry.highlight = enabled;
                    let (auto, highlight) = (entry.auto, entry.highlight);
                    self.send(EngineCommand::SetUserRule { id, auto, highlight });
                }
            }
            Message::RunUserRule(id) => {
                if matches!(&self.screen, Screen::Game(board) if board.outcome.is_none()) {
                    self.send(EngineCommand::RunUserRule {
                        generation: self.generation,
                        id,
                    });
                }
            }
            Message::RemoveUserRule(id) => {
                let before = self.user_rules.len();
                self.user_rules.retain(|entry| entry.id != id);
                if self.user_rules.len() != before {
                    self.send(EngineCommand::RemoveUserRule { id });
                }
            }
            other => self.update_editor_message(&other),
        }
    }

    #[cfg(feature = "pattern")]
    fn handle_add_user_rule(&mut self) {
        if !self.editor.has_actions() {
            return;
        }
        let id = self.next_rule_id;
        self.next_rule_id += 1;
        let display_number = self.next_custom_rule_number;
        self.next_custom_rule_number += 1;
        let name: Box<str> = format!(
            "Custom #{display_number} ({}×{})",
            self.editor.width.into_inner(),
            self.editor.height.into_inner()
        )
        .into_boxed_str();
        let draft = Box::new(self.editor.draft());
        self.user_rules.push(UserRuleSummary {
            id,
            name: name.clone(),
            auto: true,
            highlight: true,
        });
        self.send(EngineCommand::AddUserRule { id, name, draft });
    }

    #[cfg(feature = "pattern")]
    fn update_editor_message(&mut self, message: &Message) {
        let mut preview_dirty = false;
        match *message {
            Message::SetEditorWidth(width) => {
                if let Ok(dim) = PatternDim::try_new(width) {
                    self.editor.width = dim;
                    preview_dirty = self.editor.preview;
                }
            }
            Message::SetEditorHeight(height) => {
                if let Ok(dim) = PatternDim::try_new(height) {
                    self.editor.height = dim;
                    preview_dirty = self.editor.preview;
                }
            }
            Message::ToggleEditorPreview(enabled) => {
                self.editor.preview = enabled;
                preview_dirty = true;
            }
            Message::ClearEditor => {
                self.editor.clear();
                preview_dirty = self.editor.preview;
            }
            Message::CycleEditorPredicate { x, y } if x < 7 && y < 7 => {
                self.editor.predicates[y][x] = self.editor.predicates[y][x].next();
                preview_dirty = self.editor.preview;
            }
            Message::CycleEditorAction { x, y } if x < 7 && y < 7 => {
                self.editor.actions[y][x] = next_rule_action(self.editor.actions[y][x]);
                preview_dirty = self.editor.preview;
            }
            _ => {}
        }

        if preview_dirty {
            let preview = self.editor.preview.then(|| Box::new(self.editor.draft()));
            self.send(EngineCommand::SetEditorPreview(preview));
        }
    }

    #[cfg_attr(
        not(any(feature = "pattern", feature = "solver")),
        allow(
            clippy::unused_self,
            reason = "no overlay caches when pattern and solver are disabled"
        )
    )]
    fn clear_overlay_caches(&mut self) {
        #[cfg(feature = "pattern")]
        {
            self.cached_highlights.clear();
            self.cached_match_counts.clear();
        }
        #[cfg(feature = "solver")]
        self.cached_probabilities.clear();
    }
}

#[cfg(feature = "solver")]
pub(crate) fn probability_display_percent(prob: CellProbability) -> u8 {
    if prob.is_certain_safe() {
        return 0;
    }
    if prob.is_certain_mine() {
        return 100;
    }
    let scaled = (prob.value().clamp(0.0, 1.0) * 100.0).round();
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "scaled is bounded in 0..=100"
    )]
    let pct = scaled as u8;
    pct.clamp(1, 99)
}

#[cfg(feature = "solver")]
pub(crate) fn format_probability(prob: CellProbability) -> String {
    let pct = probability_display_percent(prob);
    let prefix = if prob.is_exact() { "" } else { "~" };
    format!("{prefix}{}.{:02}", pct / 100, pct % 100)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    #[cfg(any(feature = "pattern", feature = "solver"))]
    use minysweeper_lib::board::CellMark;
    use minysweeper_lib::board::{Board, BoardHeight, BoardWidth, CellAction, CoordX, CoordY, Dimensions, GameStatus};

    use super::*;
    use crate::engine::{GameOutcome, TileVisual};
    #[cfg(feature = "pattern")]
    use crate::patterns::{EditorPredicate, HighlightKind};

    fn coord(x: u8, y: u8) -> Coord {
        Coord::builder()
            .x(CoordX::try_new(x).unwrap())
            .y(CoordY::try_new(y).unwrap())
            .build()
    }

    fn dims(width: u8, height: u8) -> Dimensions {
        Dimensions::builder()
            .width(BoardWidth::try_new(width).unwrap())
            .height(BoardHeight::try_new(height).unwrap())
            .build()
    }

    fn pump_engine(app: &mut Minysweeper) -> Vec<EngineEvent> {
        if !app.is_engine_busy() {
            return Vec::new();
        }
        let sync_rx = app.engine_rx.clone().to_sync();
        let mut events = Vec::new();
        while app.is_engine_busy() {
            let event = sync_rx
                .recv_timeout(Duration::from_secs(5))
                .expect("engine worker should respond within timeout");
            let is_idle = matches!(event, EngineEvent::Idle { .. });
            if !is_idle {
                events.push(event.clone());
            }
            app.update(Message::Engine(event));
        }
        events
    }

    fn load_board(app: &mut Minysweeper, board: Board) {
        app.generation += 1;
        app.notice = None;
        app.clear_overlay_caches();
        app.send(EngineCommand::LoadBoard {
            generation: app.generation,
            board: Box::new(board),
        });
        pump_engine(app);
    }

    #[test]
    fn test_menu_setup_clamps_mines_and_starts_game() {
        let mut app = Minysweeper::boot();
        assert_eq!(app.screen, Screen::Menu);
        assert_eq!(app.setup.active_preset(), Some(Preset::Beginner));

        app.update(Message::ApplyPreset(Preset::Expert));
        assert_eq!(app.setup.width.into_inner(), 30);
        assert_eq!(app.setup.height.into_inner(), 16);
        assert_eq!(app.setup.mine_count, 99);
        assert_eq!(app.setup.active_preset(), Some(Preset::Expert));

        app.update(Message::SetWidth(5));
        app.update(Message::SetHeight(5));
        assert_eq!(app.setup.mine_count, 24);
        assert_eq!(app.setup.active_preset(), None);

        app.update(Message::StartGame);
        pump_engine(&mut app);
        assert!(matches!(app.screen, Screen::Game(BoardView { outcome: None, .. })));
    }

    #[test]
    fn test_right_click_cycles_flag_and_question() {
        let mut app = Minysweeper::boot();
        app.update(Message::StartGame);
        let target = coord(0, 0);

        app.update(Message::CycleMark(target));
        pump_engine(&mut app);
        let Screen::Game(board) = &app.screen else {
            panic!("expected Game screen");
        };
        assert_eq!(board.get(target), TileVisual::Flagged);

        app.update(Message::CycleMark(target));
        pump_engine(&mut app);
        let Screen::Game(board) = &app.screen else {
            panic!("expected Game screen");
        };
        assert_eq!(board.get(target), TileVisual::Question);

        app.update(Message::CycleMark(target));
        pump_engine(&mut app);
        let Screen::Game(board) = &app.screen else {
            panic!("expected Game screen");
        };
        assert_eq!(board.get(target), TileVisual::Unrevealed);
    }

    #[test]
    fn test_loss_and_victory_transitions_and_return_to_menu() {
        let mut app = Minysweeper::boot();
        app.update(Message::SetWidth(5));
        app.update(Message::SetHeight(5));
        app.update(Message::SetMines(0));
        app.update(Message::StartGame);
        app.update(Message::Reveal(coord(0, 0)));
        pump_engine(&mut app);
        assert!(matches!(
            app.screen,
            Screen::Game(BoardView {
                outcome: Some(GameOutcome::Won),
                ..
            })
        ));

        app.update(Message::ReturnToMenu);
        pump_engine(&mut app);
        assert_eq!(app.screen, Screen::Menu);

        #[cfg(feature = "pattern")]
        app.update(Message::SetBuiltinAuto {
            rule: BuiltinRule::FlagClearMines,
            enabled: false,
        });
        let fixed_board = Board::from_mines(dims(5, 5), [coord(4, 4)]).unwrap();
        load_board(&mut app, fixed_board);
        app.update(Message::Reveal(coord(4, 4)));
        pump_engine(&mut app);
        assert!(matches!(
            app.screen,
            Screen::Game(BoardView {
                outcome: Some(GameOutcome::Lost { exploded_at }),
                ..
            }) if exploded_at == coord(4, 4)
        ));

        app.update(Message::ReturnToMenu);
        pump_engine(&mut app);
        assert_eq!(app.screen, Screen::Menu);
    }

    #[test]
    fn test_click_to_chord_reveals_neighbors() {
        let mut app = Minysweeper::boot();
        #[cfg(feature = "pattern")]
        {
            app.update(Message::SetBuiltinAuto {
                rule: BuiltinRule::Chord,
                enabled: false,
            });
            app.update(Message::SetBuiltinAuto {
                rule: BuiltinRule::FlagClearMines,
                enabled: false,
            });
        }
        let wall = [coord(2, 0), coord(2, 1), coord(2, 2), coord(2, 3), coord(2, 4)];
        load_board(&mut app, Board::from_mines(dims(5, 5), wall).unwrap());

        app.update(Message::Reveal(coord(3, 0)));
        app.update(Message::CycleMark(coord(2, 0)));
        app.update(Message::CycleMark(coord(2, 1)));
        pump_engine(&mut app);

        app.update(Message::ChordTile(coord(3, 0)));
        pump_engine(&mut app);

        let Screen::Game(board) = &app.screen else {
            panic!("expected Game screen");
        };
        assert!(board.get(coord(4, 0)).is_revealed());
    }

    #[test]
    fn test_middle_click_flag_chord_flags_forced_mines() {
        let mut app = Minysweeper::boot();
        #[cfg(feature = "pattern")]
        {
            app.update(Message::SetBuiltinAuto {
                rule: BuiltinRule::FloodFill,
                enabled: false,
            });
            app.update(Message::SetBuiltinAuto {
                rule: BuiltinRule::Chord,
                enabled: false,
            });
            app.update(Message::SetBuiltinAuto {
                rule: BuiltinRule::FlagClearMines,
                enabled: false,
            });
        }
        let mut board = Board::from_mines(dims(5, 5), [coord(0, 0), coord(2, 0), coord(4, 4)]).unwrap();
        for c in [
            coord(1, 0),
            coord(0, 1),
            coord(1, 1),
            coord(2, 1),
            coord(0, 2),
            coord(1, 2),
            coord(2, 2),
        ] {
            board.apply(c, CellAction::Reveal).unwrap();
        }
        load_board(&mut app, board);

        app.update(Message::FlagChordTile(coord(1, 1)));
        pump_engine(&mut app);

        let Screen::Game(view) = &app.screen else {
            panic!("expected Game screen");
        };
        assert_eq!(view.get(coord(0, 0)), TileVisual::Flagged);
        assert_eq!(view.get(coord(2, 0)), TileVisual::Flagged);
        assert_eq!(view.outcome, None);
    }

    #[test]
    fn test_stale_generation_events_are_ignored() {
        let mut app = Minysweeper::boot();
        app.update(Message::StartGame);
        pump_engine(&mut app);
        let active_generation = app.generation;

        app.update(Message::Engine(EngineEvent::BoardDelta {
            generation: active_generation - 1,
            status: GameStatus::Won,
            outcome: Some(GameOutcome::Won),
            notice: Some(String::from("stale")),
            changed_cells: vec![(0, TileVisual::WonFlag)],
        }));

        let Screen::Game(board) = &app.screen else {
            panic!("expected Game screen");
        };
        assert_eq!(board.outcome, None);
        assert_eq!(app.notice, None);
        assert_eq!(board.get(coord(0, 0)), TileVisual::Unrevealed);
    }

    #[cfg(feature = "pattern")]
    #[test]
    fn test_disabling_auto_flood_stops_automatic_expansion() {
        let mut app = Minysweeper::boot();
        app.update(Message::SetWidth(5));
        app.update(Message::SetHeight(5));
        app.update(Message::SetMines(0));
        app.update(Message::SetBuiltinAuto {
            rule: BuiltinRule::FloodFill,
            enabled: false,
        });
        app.update(Message::StartGame);
        app.update(Message::Reveal(coord(0, 0)));
        pump_engine(&mut app);

        let Screen::Game(board) = &app.screen else {
            panic!("expected Game screen");
        };
        assert_eq!(board.outcome, None);
        assert_eq!(board.get(coord(1, 0)), TileVisual::Unrevealed);

        app.update(Message::SetBuiltinAuto {
            rule: BuiltinRule::FloodFill,
            enabled: true,
        });
        pump_engine(&mut app);
        assert!(matches!(
            app.screen,
            Screen::Game(BoardView {
                outcome: Some(GameOutcome::Won),
                ..
            })
        ));
    }

    #[cfg(feature = "pattern")]
    #[test]
    fn test_adding_user_pattern_mid_game_applies_immediately() {
        let mut app = Minysweeper::boot();
        app.update(Message::SetBuiltinAuto {
            rule: BuiltinRule::FloodFill,
            enabled: false,
        });
        app.update(Message::SetBuiltinAuto {
            rule: BuiltinRule::FlagClearMines,
            enabled: false,
        });
        app.update(Message::SetBuiltinAuto {
            rule: BuiltinRule::Chord,
            enabled: false,
        });

        let mut board = Board::from_mines(dims(5, 5), [coord(4, 4)]).unwrap();
        board.apply(coord(3, 3), CellAction::Reveal).unwrap();
        load_board(&mut app, board);

        app.update(Message::AddUserRule);
        pump_engine(&mut app);

        let Screen::Game(board_view) = &app.screen else {
            panic!("expected Game screen");
        };
        assert!((0..5u8).any(|y| (0..5u8).any(|x| board_view.get(coord(x, y)) == TileVisual::Flagged)));
    }

    #[cfg(feature = "pattern")]
    fn disable_all_builtin_auto(app: &mut Minysweeper) {
        for rule in [BuiltinRule::FloodFill, BuiltinRule::Chord, BuiltinRule::FlagClearMines] {
            app.update(Message::SetBuiltinAuto { rule, enabled: false });
        }
    }

    #[cfg(feature = "pattern")]
    #[test]
    fn test_builtin_pattern_toggles_highlights_and_runs_for_two_blanks_chord_and_flood() {
        let mut app = Minysweeper::boot();
        disable_all_builtin_auto(&mut app);

        // Corner 2 at (1, 1) with mines at (0, 0) and (1, 0): leave only (0, 0) and (1, 0) blank with 0 flags
        let mut board = Board::from_mines(dims(5, 5), [coord(0, 0), coord(1, 0)]).unwrap();
        for c in [
            coord(2, 0),
            coord(0, 1),
            coord(1, 1),
            coord(2, 1),
            coord(0, 2),
            coord(1, 2),
            coord(2, 2),
        ] {
            board.apply(c, CellAction::Reveal).unwrap();
        }
        load_board(&mut app, board);

        app.update(Message::SetBuiltinHighlight {
            rule: BuiltinRule::FlagClearMines,
            enabled: true,
        });
        pump_engine(&mut app);
        assert!(app.cached_match_counts.flag_mines >= 1);
        assert_eq!(app.cached_highlights.get(coord(1, 1)), HighlightKind::Matched);
        assert_eq!(app.cached_highlights.get(coord(0, 0)), HighlightKind::Flag);
        assert_eq!(app.cached_highlights.get(coord(1, 0)), HighlightKind::Flag);

        app.update(Message::SetBuiltinHighlight {
            rule: BuiltinRule::FlagClearMines,
            enabled: false,
        });
        pump_engine(&mut app);
        assert_eq!(app.cached_highlights.get(coord(1, 1)), HighlightKind::None);
        assert_eq!(app.cached_highlights.get(coord(0, 0)), HighlightKind::None);

        app.update(Message::RunBuiltin(BuiltinRule::FlagClearMines));
        pump_engine(&mut app);
        let Screen::Game(board_view) = &app.screen else {
            panic!("expected Game screen");
        };
        assert_eq!(board_view.get(coord(0, 0)), TileVisual::Flagged);
        assert_eq!(board_view.get(coord(1, 0)), TileVisual::Flagged);
        assert_eq!(app.cached_match_counts.flag_mines, 0);

        // Chording: 2 at (1, 1) with both mines flagged at (1, 0) and (2, 0) and blank safe neighbors
        let mut chord_board = Board::from_mines(dims(5, 5), [coord(1, 0), coord(2, 0)]).unwrap();
        chord_board.apply(coord(1, 1), CellAction::Reveal).unwrap();
        chord_board
            .apply(coord(1, 0), CellAction::SetMark(CellMark::Flagged))
            .unwrap();
        chord_board
            .apply(coord(2, 0), CellAction::SetMark(CellMark::Flagged))
            .unwrap();
        load_board(&mut app, chord_board);

        app.update(Message::SetBuiltinHighlight {
            rule: BuiltinRule::Chord,
            enabled: true,
        });
        pump_engine(&mut app);
        assert!(app.cached_match_counts.chord >= 1);
        assert_eq!(app.cached_highlights.get(coord(1, 1)), HighlightKind::Matched);
        assert_eq!(app.cached_highlights.get(coord(0, 0)), HighlightKind::Reveal);
        assert_eq!(app.cached_highlights.get(coord(2, 1)), HighlightKind::Reveal);

        app.update(Message::SetBuiltinHighlight {
            rule: BuiltinRule::Chord,
            enabled: false,
        });
        pump_engine(&mut app);
        assert_eq!(app.cached_highlights.get(coord(0, 0)), HighlightKind::None);

        app.update(Message::RunBuiltin(BuiltinRule::Chord));
        pump_engine(&mut app);
        let Screen::Game(board_view) = &app.screen else {
            panic!("expected Game screen");
        };
        assert!(board_view.get(coord(0, 0)).is_revealed());
        assert!(board_view.get(coord(2, 1)).is_revealed());

        // Flood fill: 0 at (0, 0) with adjacent blank neighbors
        let mut flood_board = Board::from_mines(dims(5, 5), [coord(4, 4)]).unwrap();
        flood_board.apply(coord(0, 0), CellAction::Reveal).unwrap();
        load_board(&mut app, flood_board);

        app.update(Message::SetBuiltinHighlight {
            rule: BuiltinRule::FloodFill,
            enabled: true,
        });
        pump_engine(&mut app);
        assert_eq!(app.cached_match_counts.flood, 1);
        assert_eq!(app.cached_highlights.get(coord(0, 0)), HighlightKind::Matched);
        assert_eq!(app.cached_highlights.get(coord(1, 0)), HighlightKind::Reveal);

        app.update(Message::SetBuiltinAuto {
            rule: BuiltinRule::FloodFill,
            enabled: true,
        });
        pump_engine(&mut app);
        let Screen::Game(board_view) = &app.screen else {
            panic!("expected Game screen");
        };
        assert!(board_view.get(coord(2, 2)).is_revealed());
    }

    #[cfg(feature = "pattern")]
    #[test]
    fn test_auto_rules_break_conflicting_mark_loop() {
        let mut app = Minysweeper::boot();
        app.update(Message::SetBuiltinAuto {
            rule: BuiltinRule::FloodFill,
            enabled: false,
        });
        app.update(Message::SetBuiltinAuto {
            rule: BuiltinRule::Chord,
            enabled: false,
        });
        app.update(Message::SetBuiltinAuto {
            rule: BuiltinRule::FlagClearMines,
            enabled: true,
        });

        let mut board = Board::from_mines(dims(5, 5), [coord(0, 0)]).unwrap();
        for c in [
            coord(1, 0),
            coord(2, 0),
            coord(0, 1),
            coord(1, 1),
            coord(2, 1),
            coord(0, 2),
            coord(1, 2),
        ] {
            board.apply(c, CellAction::Reveal).unwrap();
        }
        load_board(&mut app, board);

        app.update(Message::ClearEditor);
        app.update(Message::SetEditorWidth(1));
        app.update(Message::SetEditorHeight(1));
        // Cycle Any -> Unrevealed -> Flagged
        while app.editor.predicates[0][0] != EditorPredicate::Flagged {
            app.update(Message::CycleEditorPredicate { x: 0, y: 0 });
        }
        // Cycle None -> Reveal -> Flag -> Question -> Unmark
        for _ in 0..4 {
            app.update(Message::CycleEditorAction { x: 0, y: 0 });
        }
        app.update(Message::AddUserRule);
        app.update(Message::Reveal(coord(2, 2)));
        pump_engine(&mut app);

        assert!(app.notice.is_some());
    }

    #[test]
    fn test_engine_busy_tracks_in_flight_requests_until_idle() {
        let mut app = Minysweeper::boot();
        assert!(!app.is_engine_busy());

        app.update(Message::StartGame);
        assert!(app.is_engine_busy());

        pump_engine(&mut app);
        assert!(!app.is_engine_busy());
    }

    #[cfg(feature = "solver")]
    #[test]
    fn test_probability_overlay_and_contradiction_flow() {
        let mut app = Minysweeper::boot();
        app.update(Message::ToggleProbabilities(true));
        load_board(
            &mut app,
            Board::builder().dimensions(dims(9, 9)).mine_count(10).seed(1).build(),
        );
        app.update(Message::Reveal(coord(4, 4)));
        pump_engine(&mut app);

        assert!(matches!(app.screen, Screen::Game(_)));
        assert!(!app.is_engine_busy());
        if matches!(app.screen, Screen::Game(ref board) if board.outcome.is_none()) {
            assert!(!app.cached_probabilities.contradiction);
            assert!(app.cached_probabilities.outside.is_some());
        }

        let mut bad_board = Board::from_mines(dims(5, 5), [coord(4, 4)]).unwrap();
        bad_board.apply(coord(0, 0), CellAction::Reveal).unwrap();
        bad_board
            .apply(coord(1, 0), CellAction::SetMark(CellMark::Flagged))
            .unwrap();
        load_board(&mut app, bad_board);
        assert!(app.cached_probabilities.contradiction);
    }

    #[cfg(all(feature = "pattern", feature = "solver"))]
    #[test]
    fn test_non_board_pattern_actions_do_not_trigger_probability_recompute() {
        let mut app = Minysweeper::boot();
        app.update(Message::ToggleProbabilities(true));
        app.update(Message::StartGame);
        app.update(Message::Reveal(coord(0, 0)));
        pump_engine(&mut app);

        app.update(Message::TogglePatternsSidebar);
        app.update(Message::SetBuiltinHighlight {
            rule: BuiltinRule::FlagClearMines,
            enabled: true,
        });
        app.update(Message::SetBuiltinHighlight {
            rule: BuiltinRule::FlagClearMines,
            enabled: false,
        });
        app.update(Message::ToggleEditorPreview(true));
        app.update(Message::SetEditorWidth(3));
        app.update(Message::CycleEditorPredicate { x: 0, y: 0 });
        app.update(Message::CycleEditorAction { x: 0, y: 0 });
        app.update(Message::ClearEditor);
        let events = pump_engine(&mut app);

        assert!(
            !events
                .iter()
                .any(|event| matches!(event, EngineEvent::ProbabilitiesUpdated { .. }))
        );
    }

    #[cfg(feature = "pattern")]
    #[test]
    fn test_editor_preview_highlights_actionless_pattern() {
        let mut app = Minysweeper::boot();
        app.update(Message::SetBuiltinAuto {
            rule: BuiltinRule::FloodFill,
            enabled: false,
        });
        app.update(Message::SetBuiltinAuto {
            rule: BuiltinRule::Chord,
            enabled: false,
        });
        app.update(Message::SetBuiltinAuto {
            rule: BuiltinRule::FlagClearMines,
            enabled: false,
        });
        for rule_id in 1..=4 {
            app.update(Message::ToggleUserRuleHighlight {
                id: rule_id,
                enabled: false,
            });
        }

        let mut board = Board::from_mines(dims(5, 5), [coord(4, 4)]).unwrap();
        board.apply(coord(3, 3), CellAction::Reveal).unwrap();
        load_board(&mut app, board);

        app.update(Message::ClearEditor);
        app.update(Message::SetEditorWidth(2));
        app.update(Message::SetEditorHeight(1));
        while app.editor.predicates[0][0] != EditorPredicate::Revealed(1) {
            app.update(Message::CycleEditorPredicate { x: 0, y: 0 });
        }
        app.update(Message::CycleEditorPredicate { x: 1, y: 0 }); // Any -> Unrevealed
        app.update(Message::ToggleEditorPreview(true));
        pump_engine(&mut app);

        assert_eq!(app.cached_highlights.get(coord(3, 3)), HighlightKind::Matched);
        assert_eq!(app.cached_highlights.get(coord(4, 3)), HighlightKind::Matched);
    }

    #[cfg(feature = "pattern")]
    #[test]
    fn test_conflicting_mark_loop_notice_clears_when_resolved() {
        let mut app = Minysweeper::boot();
        app.update(Message::SetBuiltinAuto {
            rule: BuiltinRule::FloodFill,
            enabled: false,
        });
        app.update(Message::SetBuiltinAuto {
            rule: BuiltinRule::Chord,
            enabled: false,
        });
        app.update(Message::SetBuiltinAuto {
            rule: BuiltinRule::FlagClearMines,
            enabled: true,
        });

        let mut board = Board::from_mines(dims(5, 5), [coord(0, 0)]).unwrap();
        for c in [
            coord(1, 0),
            coord(2, 0),
            coord(0, 1),
            coord(1, 1),
            coord(2, 1),
            coord(0, 2),
            coord(1, 2),
        ] {
            board.apply(c, CellAction::Reveal).unwrap();
        }
        load_board(&mut app, board);

        app.update(Message::ClearEditor);
        app.update(Message::SetEditorWidth(1));
        app.update(Message::SetEditorHeight(1));
        while app.editor.predicates[0][0] != EditorPredicate::Flagged {
            app.update(Message::CycleEditorPredicate { x: 0, y: 0 });
        }
        for _ in 0..4 {
            app.update(Message::CycleEditorAction { x: 0, y: 0 });
        }
        app.update(Message::AddUserRule);
        app.update(Message::Reveal(coord(2, 2)));
        pump_engine(&mut app);
        assert!(app.notice.is_some());

        let custom_id = app.user_rules.last().unwrap().id;
        app.update(Message::RemoveUserRule(custom_id));
        pump_engine(&mut app);
        assert_eq!(app.notice, None);
    }

    #[cfg(feature = "pattern")]
    #[test]
    fn test_add_user_rule_ignores_empty_actions() {
        let mut app = Minysweeper::boot();
        let initial_len = app.user_rules.len();
        app.update(Message::ClearEditor);
        app.update(Message::AddUserRule);
        pump_engine(&mut app);
        assert_eq!(app.user_rules.len(), initial_len);
    }

    #[cfg(feature = "solver")]
    #[test]
    fn test_probability_formatting_guards_uncertain_boundaries() {
        assert_eq!(probability_display_percent(CellProbability::Exact(0.0)), 0);
        assert_eq!(format_probability(CellProbability::Exact(0.0)), "0.00");
        assert_eq!(probability_display_percent(CellProbability::Exact(0.003)), 1);
        assert_eq!(format_probability(CellProbability::Exact(0.003)), "0.01");
        assert_eq!(probability_display_percent(CellProbability::Exact(0.5)), 50);
        assert_eq!(format_probability(CellProbability::Exact(0.5)), "0.50");
        assert_eq!(probability_display_percent(CellProbability::Exact(0.997)), 99);
        assert_eq!(format_probability(CellProbability::Exact(0.997)), "0.99");
        assert_eq!(probability_display_percent(CellProbability::Exact(1.0)), 100);
        assert_eq!(format_probability(CellProbability::Exact(1.0)), "1.00");

        assert_eq!(probability_display_percent(CellProbability::Approximate(0.001)), 1);
        assert_eq!(format_probability(CellProbability::Approximate(0.001)), "~0.01");
        assert_eq!(probability_display_percent(CellProbability::Approximate(0.999)), 99);
        assert_eq!(format_probability(CellProbability::Approximate(0.999)), "~0.99");
    }

    #[test]
    fn test_keyboard_shortcuts_respect_screen_state() {
        let mut app = Minysweeper::boot();
        assert_eq!(app.screen, Screen::Menu);

        // Escape and Restart are ignored on Menu
        app.update(Message::KeyShortcut(Shortcut::Back));
        app.update(Message::KeyShortcut(Shortcut::Restart));
        assert_eq!(app.screen, Screen::Menu);

        // Enter starts the game from Menu
        app.update(Message::KeyShortcut(Shortcut::Confirm));
        pump_engine(&mut app);
        assert!(matches!(app.screen, Screen::Game(_)));
        let gen_after_start = app.generation;

        // Enter does not restart in Game, whereas R does
        app.update(Message::KeyShortcut(Shortcut::Confirm));
        assert_eq!(app.generation, gen_after_start);
        app.update(Message::KeyShortcut(Shortcut::Restart));
        pump_engine(&mut app);
        assert!(app.generation > gen_after_start);

        #[cfg(feature = "solver")]
        {
            assert!(!app.show_probabilities);
            app.update(Message::KeyShortcut(Shortcut::ToggleProbabilities));
            pump_engine(&mut app);
            assert!(app.show_probabilities);
        }

        #[cfg(feature = "pattern")]
        {
            let before = app.show_patterns;
            app.update(Message::KeyShortcut(Shortcut::ToggleSidebar));
            assert_eq!(app.show_patterns, !before);
        }

        // Escape returns to Menu
        app.update(Message::KeyShortcut(Shortcut::Back));
        pump_engine(&mut app);
        assert_eq!(app.screen, Screen::Menu);
    }

    #[test]
    fn test_tap_mode_and_editor_tap_mode_transitions() {
        let mut app = Minysweeper::boot();
        assert_eq!(app.tap_mode, TapMode::Reveal);

        // Shortcut is ignored on Menu
        app.update(Message::KeyShortcut(Shortcut::ToggleTapMode));
        assert_eq!(app.tap_mode, TapMode::Reveal);

        app.update(Message::StartGame);
        pump_engine(&mut app);
        app.update(Message::KeyShortcut(Shortcut::ToggleTapMode));
        assert_eq!(app.tap_mode, TapMode::Flag);

        app.update(Message::SetTapMode(TapMode::Reveal));
        assert_eq!(app.tap_mode, TapMode::Reveal);

        #[cfg(feature = "pattern")]
        {
            assert_eq!(app.editor_tap_mode, EditorTapMode::Predicate);
            app.update(Message::SetEditorTapMode(EditorTapMode::Action));
            assert_eq!(app.editor_tap_mode, EditorTapMode::Action);
        }
    }

    #[cfg(feature = "pattern")]
    #[test]
    fn test_builtin_and_standard_patterns_are_not_highlighted_by_default() {
        let app = Minysweeper::boot();
        assert!(!app.builtins.flood.highlight);
        assert!(!app.builtins.chord.highlight);
        assert!(!app.builtins.flag_mines.highlight);
        assert_ne!(app.user_rules.len(), 0);
        assert!(app.user_rules.iter().all(|rule| !rule.highlight));
    }

    #[cfg(feature = "solver")]
    #[test]
    fn test_auto_solve_certain_flags_100_and_reveals_0_only_when_probabilities_shown() {
        let mut app = Minysweeper::boot();
        #[cfg(feature = "pattern")]
        {
            app.update(Message::SetBuiltinAuto {
                rule: BuiltinRule::FloodFill,
                enabled: false,
            });
            app.update(Message::SetBuiltinAuto {
                rule: BuiltinRule::Chord,
                enabled: false,
            });
            app.update(Message::SetBuiltinAuto {
                rule: BuiltinRule::FlagClearMines,
                enabled: false,
            });
        }

        // 5x5 board with a single mine at (0, 0).
        // Revealing (4, 4) reveals 0; with FloodFill disabled, only (4, 4) is revealed,
        // so its neighbors (3,3), (4,3), (3,4) are 0% safe!
        let mut board = Board::from_mines(dims(5, 5), [coord(0, 0)]).unwrap();
        board.apply(coord(4, 4), CellAction::Reveal).unwrap();
        load_board(&mut app, board);

        // Enabling auto-solve while show_probabilities is false must NOT mutate the board
        app.update(Message::ToggleAutoSolveCertain(true));
        pump_engine(&mut app);
        let Screen::Game(view) = &app.screen else {
            panic!("expected Game screen");
        };
        assert_eq!(view.get(coord(3, 4)), TileVisual::Unrevealed);
        assert_eq!(view.get(coord(0, 0)), TileVisual::Unrevealed);

        // Enabling show_probabilities activates auto-solve: cascades 0% reveals & flags 100% mine at (0, 0) -> Won
        app.update(Message::ToggleProbabilities(true));
        pump_engine(&mut app);
        let Screen::Game(view) = &app.screen else {
            panic!("expected Game screen");
        };
        assert_eq!(view.outcome, Some(GameOutcome::Won));
        assert_eq!(view.get(coord(0, 0)), TileVisual::WonFlag);
    }
}
