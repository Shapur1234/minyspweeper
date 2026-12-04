//! Native and WebAssembly Iced GUI for Minysweeper

use std::collections::{BTreeMap, BTreeSet};

use iced::{
    Alignment, Background, Border, Color, Element, Fill, Size, Theme,
    widget::{button, center, checkbox, column, container, mouse_area, responsive, row, scrollable, slider, text},
};
use minysweeper_lib::{
    board::{
        Board, BoardHeight, BoardWidth, CellAction, CellMark, Coord, Dimensions, GameStatus, MineCount, PlayerCell,
        TrueCell,
    },
    pattern::{
        BuiltinRule, CellPredicate, DynamicPattern, PatternAnchor, PatternDim, PatternRule, RuleAction, RuleMatch,
        standard_patterns,
    },
    solver::solve_border_probabilities,
};

const MAX_TILE_SIZE: f32 = 34.0;
const MIN_TILE_SIZE: f32 = 8.0;
const TILE_SPACING: f32 = 2.0;
const EDITOR_TILE_SIZE: f32 = 32.0;
const SIDEBAR_WIDTH: f32 = 340.0;
const HEADER_HEIGHT: f32 = 44.0;

fn main() -> Result<(), String> {
    init_logging();

    iced::application(Minysweeper::default, Minysweeper::update, Minysweeper::view)
        .title("Minysweeper")
        .centered()
        .run()
        .map_err(|error| format!("Failed to run Minysweeper GUI - {error}"))
}

fn init_logging() {
    #[cfg(target_arch = "wasm32")]
    {
        console_log::init().expect("Failed to initialize browser console logger");
        std::panic::set_hook(Box::new(console_error_panic_hook::hook));
    }

    #[cfg(not(target_arch = "wasm32"))]
    tracing_subscriber::fmt::init();
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct GameSetup {
    width: BoardWidth,
    height: BoardHeight,
    mine_count: u16,
    no_guessing: bool,
}

impl Default for GameSetup {
    fn default() -> Self {
        Self {
            width: BoardWidth::default(),
            height: BoardHeight::default(),
            mine_count: 10,
            no_guessing: false,
        }
    }
}

impl GameSetup {
    fn dimensions(self) -> Dimensions {
        Dimensions::builder().width(self.width).height(self.height).build()
    }

    fn max_mines(self) -> u16 {
        self.dimensions().cell_count().saturating_sub(1)
    }

    fn clamp_mines(&mut self) {
        self.mine_count = self.mine_count.min(self.max_mines());
    }

    fn build_board(self) -> Board {
        Board::builder()
            .dimensions(self.dimensions())
            .mine_count(self.mine_count)
            .no_guessing(self.no_guessing)
            .build()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EditorPredicate {
    Any,
    Unrevealed,
    Flagged,
    Question,
    OutOfBounds,
    Revealed(u8),
}

impl EditorPredicate {
    const fn next(self) -> Self {
        match self {
            Self::Any => Self::Unrevealed,
            Self::Unrevealed => Self::Flagged,
            Self::Flagged => Self::Question,
            Self::Question => Self::OutOfBounds,
            Self::OutOfBounds => Self::Revealed(0),
            Self::Revealed(n) if n < 8 => Self::Revealed(n + 1),
            Self::Revealed(_) => Self::Any,
        }
    }

    const fn to_predicate(self) -> CellPredicate {
        match self {
            Self::Any => CellPredicate::ANY,
            Self::Unrevealed => CellPredicate::UNREVEALED,
            Self::Flagged => CellPredicate::FLAGGED,
            Self::Question => CellPredicate::QUESTION,
            Self::OutOfBounds => CellPredicate::OUT_OF_BOUNDS,
            Self::Revealed(n) => match MineCount::try_new(n) {
                Ok(count) => CellPredicate::revealed(count),
                Err(_) => CellPredicate::NONE,
            },
        }
    }

    fn label(self) -> String {
        match self {
            Self::Any => String::from("*"),
            Self::Unrevealed => String::from("."),
            Self::Flagged => String::from("F"),
            Self::Question => String::from("?"),
            Self::OutOfBounds => String::from("#"),
            Self::Revealed(n) => n.to_string(),
        }
    }
}

const fn next_rule_action(action: Option<RuleAction>) -> Option<RuleAction> {
    match action {
        None => Some(RuleAction::Reveal),
        Some(RuleAction::Reveal) => Some(RuleAction::Flag),
        Some(RuleAction::Flag) => Some(RuleAction::Question),
        Some(RuleAction::Question) => Some(RuleAction::Unmark),
        Some(RuleAction::Unmark) => None,
    }
}

const fn rule_action_tag(action: Option<RuleAction>) -> &'static str {
    match action {
        None => "",
        Some(RuleAction::Reveal) => "R",
        Some(RuleAction::Flag) => "F",
        Some(RuleAction::Question) => "?",
        Some(RuleAction::Unmark) => "U",
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PatternEditor {
    width: u8,
    height: u8,
    predicates: [[EditorPredicate; 7]; 7],
    actions: [[Option<RuleAction>; 7]; 7],
    preview: bool,
}

impl Default for PatternEditor {
    fn default() -> Self {
        let mut predicates = [[EditorPredicate::Any; 7]; 7];
        let mut actions = [[None; 7]; 7];
        predicates[0][0] = EditorPredicate::Revealed(1);
        predicates[0][1] = EditorPredicate::Unrevealed;
        actions[0][1] = Some(RuleAction::Flag);
        Self {
            width: 2,
            height: 1,
            predicates,
            actions,
            preview: false,
        }
    }
}

impl PatternEditor {
    fn build_rule(&self, name: String) -> Option<PatternRule> {
        let w = PatternDim::try_new(self.width).ok()?;
        let h = PatternDim::try_new(self.height).ok()?;
        let mut cells = [[CellPredicate::ANY; 7]; 7];
        for (y, row) in self.predicates.iter().enumerate().take(usize::from(self.height)) {
            for (x, pred) in row.iter().enumerate().take(usize::from(self.width)) {
                cells[y][x] = pred.to_predicate();
            }
        }
        let pattern = DynamicPattern::new(w, h, PatternAnchor::new(0, 0), cells).ok()?;
        PatternRule::new(name, pattern, self.actions).ok()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct UserRuleEntry {
    rule: PatternRule,
    auto: bool,
    highlight: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct RuleToggle {
    auto: bool,
    highlight: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct BuiltinSettings {
    flood: RuleToggle,
    chord: RuleToggle,
    flag_mines: RuleToggle,
}

impl Default for BuiltinSettings {
    fn default() -> Self {
        Self {
            flood: RuleToggle {
                auto: true,
                highlight: false,
            },
            chord: RuleToggle {
                auto: true,
                highlight: false,
            },
            flag_mines: RuleToggle {
                auto: true,
                highlight: false,
            },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GameOutcome {
    Won,
    Lost { exploded_at: Coord },
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Screen {
    Menu,
    Playing { board: Board },
    Finished { board: Board, outcome: GameOutcome },
}

#[derive(Debug, Clone, PartialEq)]
struct Minysweeper {
    setup: GameSetup,
    screen: Screen,
    builtins: BuiltinSettings,
    user_rules: Vec<UserRuleEntry>,
    editor: PatternEditor,
    next_rule_id: usize,
    show_patterns: bool,
    show_probabilities: bool,
    cached_highlights: HighlightMap,
    cached_probabilities: BTreeMap<Coord, f64>,
}

impl Default for Minysweeper {
    fn default() -> Self {
        let user_rules = standard_patterns()
            .into_iter()
            .map(|rule| UserRuleEntry {
                rule,
                auto: false,
                highlight: true,
            })
            .collect();

        Self {
            setup: GameSetup::default(),
            screen: Screen::Menu,
            builtins: BuiltinSettings::default(),
            user_rules,
            editor: PatternEditor::default(),
            next_rule_id: 1,
            show_patterns: true,
            show_probabilities: false,
            cached_highlights: HighlightMap::default(),
            cached_probabilities: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Message {
    SetWidth(u8),
    SetHeight(u8),
    SetMines(u16),
    ToggleNoGuessing(bool),
    ApplyPreset { width: u8, height: u8, mines: u16 },
    StartGame,
    ReturnToMenu,
    Reveal(Coord),
    CycleMark(Coord),
    ToggleAutoFlood(bool),
    ToggleHighlightFlood(bool),
    RunFlood,
    ToggleAutoChord(bool),
    ToggleHighlightChord(bool),
    RunChord,
    ToggleAutoFlagMines(bool),
    ToggleHighlightFlagMines(bool),
    RunFlagMines,
    TogglePatternsSidebar,
    ToggleProbabilities(bool),
    SetEditorWidth(u8),
    SetEditorHeight(u8),
    ToggleEditorPreview(bool),
    CycleEditorPredicate { x: usize, y: usize },
    CycleEditorAction { x: usize, y: usize },
    AddUserRule,
    ToggleUserRuleAuto { index: usize, enabled: bool },
    ToggleUserRuleHighlight { index: usize, enabled: bool },
    RunUserRule(usize),
    RemoveUserRule(usize),
}

impl Minysweeper {
    fn update(&mut self, message: Message) {
        match message {
            Message::SetWidth(_)
            | Message::SetHeight(_)
            | Message::SetMines(_)
            | Message::ToggleNoGuessing(_)
            | Message::ApplyPreset { .. } => {
                self.update_setup(message);
            }
            Message::StartGame => {
                self.screen = Screen::Playing {
                    board: self.setup.build_board(),
                };
            }
            Message::ReturnToMenu => self.screen = Screen::Menu,
            Message::Reveal(coord) => {
                self.apply_action(coord, CellAction::Reveal);
                self.run_auto_rules();
            }
            Message::CycleMark(coord) => {
                self.apply_action(coord, CellAction::CycleMark);
                self.run_auto_rules();
            }
            Message::ToggleAutoFlood(enabled) => {
                self.builtins.flood.auto = enabled;
                if enabled {
                    self.run_auto_rules();
                }
            }
            Message::ToggleHighlightFlood(enabled) => self.builtins.flood.highlight = enabled,
            Message::RunFlood => self.run_builtin_once(BuiltinRule::FloodFill),
            Message::ToggleAutoChord(enabled) => {
                self.builtins.chord.auto = enabled;
                if enabled {
                    self.run_auto_rules();
                }
            }
            Message::ToggleHighlightChord(enabled) => self.builtins.chord.highlight = enabled,
            Message::RunChord => self.run_builtin_once(BuiltinRule::Chord),
            Message::ToggleAutoFlagMines(enabled) => {
                self.builtins.flag_mines.auto = enabled;
                if enabled {
                    self.run_auto_rules();
                }
            }
            Message::ToggleHighlightFlagMines(enabled) => self.builtins.flag_mines.highlight = enabled,
            Message::RunFlagMines => self.run_builtin_once(BuiltinRule::FlagClearMines),
            Message::TogglePatternsSidebar => {
                self.show_patterns = !self.show_patterns;
                return;
            }
            Message::ToggleProbabilities(enabled) => self.show_probabilities = enabled,
            _ => self.update_pattern_message(message),
        }
        self.refresh_overlays();
    }

    fn update_setup(&mut self, message: Message) {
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
            Message::ToggleNoGuessing(enabled) => {
                self.setup.no_guessing = enabled;
            }
            Message::ApplyPreset { width, height, mines } => {
                if let (Ok(width), Ok(height)) = (BoardWidth::try_new(width), BoardHeight::try_new(height)) {
                    self.setup = GameSetup {
                        width,
                        height,
                        mine_count: mines.min(u16::from(width.into_inner()) * u16::from(height.into_inner())),
                        no_guessing: self.setup.no_guessing,
                    };
                }
            }
            _ => {}
        }
    }

    fn update_pattern_message(&mut self, message: Message) {
        match message {
            Message::SetEditorWidth(w) => self.editor.width = w.clamp(1, 7),
            Message::SetEditorHeight(h) => self.editor.height = h.clamp(1, 7),
            Message::ToggleEditorPreview(enabled) => self.editor.preview = enabled,
            Message::CycleEditorPredicate { x, y } => {
                self.editor.predicates[y][x] = self.editor.predicates[y][x].next();
            }
            Message::CycleEditorAction { x, y } => {
                self.editor.actions[y][x] = next_rule_action(self.editor.actions[y][x]);
            }
            Message::AddUserRule => {
                let name = format!(
                    "Custom #{} ({}x{})",
                    self.next_rule_id, self.editor.width, self.editor.height
                );
                if let Some(rule) = self.editor.build_rule(name) {
                    self.next_rule_id += 1;
                    self.user_rules.push(UserRuleEntry {
                        rule,
                        auto: true,
                        highlight: true,
                    });
                    self.run_auto_rules();
                }
            }
            Message::ToggleUserRuleAuto { index, enabled } => {
                if let Some(entry) = self.user_rules.get_mut(index) {
                    entry.auto = enabled;
                    if enabled {
                        self.run_auto_rules();
                    }
                }
            }
            Message::ToggleUserRuleHighlight { index, enabled } => {
                if let Some(entry) = self.user_rules.get_mut(index) {
                    entry.highlight = enabled;
                }
            }
            Message::RunUserRule(index) => {
                if let (Screen::Playing { board }, Some(entry)) = (&mut self.screen, self.user_rules.get(index)) {
                    entry.rule.apply_once(board);
                    self.sync_finished_screen();
                    self.run_auto_rules();
                }
            }
            Message::RemoveUserRule(index) if index < self.user_rules.len() => {
                self.user_rules.remove(index);
            }
            _ => {}
        }
    }

    fn apply_action(&mut self, coord: Coord, action: CellAction) {
        let Screen::Playing { board } = &mut self.screen else {
            return;
        };
        let _ = board.apply(coord, action);
        self.sync_finished_screen();
    }

    fn run_builtin_once(&mut self, rule: BuiltinRule) {
        let Screen::Playing { board } = &mut self.screen else {
            return;
        };
        rule.apply_once(board);
        self.sync_finished_screen();
        self.run_auto_rules();
    }

    fn run_auto_rules(&mut self) {
        loop {
            let Screen::Playing { board } = &mut self.screen else {
                return;
            };

            let mut changed = 0usize;
            if self.builtins.flood.auto {
                changed += BuiltinRule::FloodFill.apply_once(board);
            }
            if self.builtins.chord.auto {
                changed += BuiltinRule::Chord.apply_once(board);
            }
            if self.builtins.flag_mines.auto {
                changed += BuiltinRule::FlagClearMines.apply_once(board);
            }
            for entry in &self.user_rules {
                if entry.auto {
                    changed += entry.rule.apply_once(board);
                }
            }

            self.sync_finished_screen();
            if changed == 0 {
                break;
            }
        }
    }

    fn sync_finished_screen(&mut self) {
        let Screen::Playing { board } = &self.screen else {
            return;
        };
        let outcome = match board.status() {
            GameStatus::Playing { .. } => return,
            GameStatus::Won => GameOutcome::Won,
            GameStatus::Lost { exploded_at } => GameOutcome::Lost { exploded_at },
        };
        self.screen = Screen::Finished {
            board: board.clone(),
            outcome,
        };
    }

    fn refresh_overlays(&mut self) {
        let Screen::Playing { board } = &self.screen else {
            self.cached_highlights = HighlightMap::default();
            self.cached_probabilities.clear();
            return;
        };
        self.cached_highlights = self.collect_highlights(board);
        self.cached_probabilities = if self.show_probabilities {
            solve_border_probabilities(board)
        } else {
            BTreeMap::new()
        };
    }

    fn collect_highlights(&self, board: &Board) -> HighlightMap {
        let mut map = HighlightMap::default();
        if self.builtins.flood.highlight {
            map.extend(BuiltinRule::FloodFill.matches(board));
        }
        if self.builtins.chord.highlight {
            map.extend(BuiltinRule::Chord.matches(board));
        }
        if self.builtins.flag_mines.highlight {
            map.extend(BuiltinRule::FlagClearMines.matches(board));
        }
        for entry in &self.user_rules {
            if entry.highlight {
                map.extend(entry.rule.matches(board));
            }
        }
        if self.editor.preview
            && let Some(draft) = self.editor.build_rule(String::from("Preview"))
        {
            map.extend(draft.matches(board));
        }
        map
    }

    fn view(&self) -> Element<'_, Message> {
        let header = container(self.header_bar()).height(HEADER_HEIGHT).width(Fill);
        let body: Element<'_, Message> = match &self.screen {
            Screen::Menu => self.menu_view(),
            Screen::Playing { board } => self.game_workspace(board, None),
            Screen::Finished { board, outcome } => self.game_workspace(board, Some(*outcome)),
        };

        column![header, body]
            .spacing(12)
            .padding(16)
            .width(Fill)
            .height(Fill)
            .into()
    }

    fn header_bar(&self) -> Element<'_, Message> {
        let prob_toggle = checkbox(self.show_probabilities)
            .label("Mine %")
            .on_toggle(Message::ToggleProbabilities);
        let patterns_toggle = button(if self.show_patterns {
            "Hide Patterns"
        } else {
            "Show Patterns"
        })
        .on_press(Message::TogglePatternsSidebar);

        match &self.screen {
            Screen::Menu => row![
                text("Minysweeper").size(24),
                container(
                    row![prob_toggle, patterns_toggle]
                        .spacing(12)
                        .align_y(Alignment::Center)
                )
                .align_x(Alignment::End)
                .width(Fill),
            ]
            .align_y(Alignment::Center)
            .height(Fill)
            .into(),
            Screen::Playing { board } => row![
                text(status_label(board.status(), self.setup.mine_count)).size(18),
                container(
                    row![
                        prob_toggle,
                        button("Restart").on_press(Message::StartGame),
                        button("Main Menu").on_press(Message::ReturnToMenu),
                        patterns_toggle,
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center)
                )
                .align_x(Alignment::End)
                .width(Fill),
            ]
            .spacing(12)
            .align_y(Alignment::Center)
            .height(Fill)
            .into(),
            Screen::Finished { outcome, .. } => {
                let banner = match outcome {
                    GameOutcome::Won => format!(
                        "Victory! All safe tiles cleared ({}x{}, {} mines)",
                        self.setup.width.into_inner(),
                        self.setup.height.into_inner(),
                        self.setup.mine_count
                    ),
                    GameOutcome::Lost { exploded_at } => format!(
                        "Game Over — Hit a mine at ({}, {}) ({}x{}, {} mines)",
                        exploded_at.x().into_inner(),
                        exploded_at.y().into_inner(),
                        self.setup.width.into_inner(),
                        self.setup.height.into_inner(),
                        self.setup.mine_count
                    ),
                };

                row![
                    text(banner).size(18),
                    container(
                        row![
                            button("Play Again").on_press(Message::StartGame),
                            button("Main Menu").on_press(Message::ReturnToMenu),
                            patterns_toggle,
                        ]
                        .spacing(8)
                    )
                    .align_x(Alignment::End)
                    .width(Fill),
                ]
                .spacing(12)
                .align_y(Alignment::Center)
                .height(Fill)
                .into()
            }
        }
    }

    fn menu_view(&self) -> Element<'_, Message> {
        let width = self.setup.width.into_inner();
        let height = self.setup.height.into_inner();
        let max_mines = self.setup.max_mines();

        let presets = row![
            button("Beginner (9x9, 10)").on_press(Message::ApplyPreset {
                width: 9,
                height: 9,
                mines: 10,
            }),
            button("Intermediate (16x16, 40)").on_press(Message::ApplyPreset {
                width: 16,
                height: 16,
                mines: 40,
            }),
            button("Expert (30x16, 99)").on_press(Message::ApplyPreset {
                width: 30,
                height: 16,
                mines: 99,
            }),
        ]
        .spacing(8);

        let controls = column![
            text(format!("Width: {width}")),
            slider(5..=50, width, Message::SetWidth).width(280),
            text(format!("Height: {height}")),
            slider(5..=50, height, Message::SetHeight).width(280),
            text(format!("Mines: {} / {max_mines}", self.setup.mine_count)),
            slider(0..=max_mines, self.setup.mine_count, Message::SetMines).width(280),
            checkbox(self.setup.no_guessing)
                .label("No Guessing (Guaranteed Solvable)")
                .on_toggle(Message::ToggleNoGuessing),
        ]
        .spacing(8)
        .align_x(Alignment::Center);

        let setup_pane = center(
            column![
                text("New Game").size(28),
                presets,
                controls,
                button("Start Game").on_press(Message::StartGame).padding([10, 24]),
            ]
            .spacing(20)
            .align_x(Alignment::Center),
        )
        .width(Fill)
        .height(Fill);

        if self.show_patterns {
            row![setup_pane, self.pattern_sidebar()]
                .spacing(16)
                .width(Fill)
                .height(Fill)
                .into()
        } else {
            setup_pane.into()
        }
    }

    fn game_workspace<'a>(&'a self, board: &'a Board, outcome: Option<GameOutcome>) -> Element<'a, Message> {
        let board_pane = container(responsive(move |size| {
            let tile_size = fit_tile_size(board.dimensions(), size);
            center(board_grid(
                board,
                outcome,
                &self.cached_highlights,
                &self.cached_probabilities,
                tile_size,
            ))
            .width(Fill)
            .height(Fill)
            .into()
        }))
        .width(Fill)
        .height(Fill);

        if self.show_patterns {
            row![board_pane, self.pattern_sidebar()]
                .spacing(16)
                .width(Fill)
                .height(Fill)
                .into()
        } else {
            board_pane.into()
        }
    }

    fn pattern_sidebar(&self) -> Element<'_, Message> {
        let builtins = column![
            text("Built-in Patterns").size(18),
            builtin_rule_row(
                self.builtins.flood,
                "Flood (0)",
                Message::ToggleAutoFlood,
                Message::ToggleHighlightFlood,
                Message::RunFlood,
            ),
            builtin_rule_row(
                self.builtins.chord,
                "Chord (1-7)",
                Message::ToggleAutoChord,
                Message::ToggleHighlightChord,
                Message::RunChord,
            ),
            builtin_rule_row(
                self.builtins.flag_mines,
                "Flag Mines",
                Message::ToggleAutoFlagMines,
                Message::ToggleHighlightFlagMines,
                Message::RunFlagMines,
            ),
        ]
        .spacing(8);

        let editor_dims = row![
            text(format!("W: {}", self.editor.width)),
            slider(1..=7, self.editor.width, Message::SetEditorWidth).width(80),
            text(format!("H: {}", self.editor.height)),
            slider(1..=7, self.editor.height, Message::SetEditorHeight).width(80),
        ]
        .spacing(6)
        .align_y(Alignment::Center);

        let editor_grid = column((0..usize::from(self.editor.height)).map(|y| {
            row((0..usize::from(self.editor.width)).map(|x| {
                let pred = self.editor.predicates[y][x];
                let act = self.editor.actions[y][x];
                let label = match rule_action_tag(act) {
                    "" => pred.label(),
                    tag => format!("{}:{tag}", pred.label()),
                };
                let btn = button(center(text(label).size(12)))
                    .width(EDITOR_TILE_SIZE)
                    .height(EDITOR_TILE_SIZE)
                    .padding(0)
                    .on_press(Message::CycleEditorPredicate { x, y });
                mouse_area(btn)
                    .on_right_press(Message::CycleEditorAction { x, y })
                    .into()
            }))
            .spacing(4)
            .into()
        }))
        .spacing(4);

        let editor_controls = row![
            button("Add Pattern").on_press(Message::AddUserRule),
            checkbox(self.editor.preview)
                .label("Preview")
                .on_toggle(Message::ToggleEditorPreview),
        ]
        .spacing(12)
        .align_y(Alignment::Center);

        let user_list = column(self.user_rules.iter().enumerate().map(|(index, entry)| {
            row![
                text(entry.rule.name()).size(13),
                checkbox(entry.auto)
                    .label("Auto")
                    .on_toggle(move |enabled| Message::ToggleUserRuleAuto { index, enabled }),
                checkbox(entry.highlight)
                    .label("Hi")
                    .on_toggle(move |enabled| Message::ToggleUserRuleHighlight { index, enabled }),
                button("Run").on_press(Message::RunUserRule(index)),
                button("X").on_press(Message::RemoveUserRule(index)),
            ]
            .spacing(6)
            .align_y(Alignment::Center)
            .into()
        }))
        .spacing(6);

        scrollable(
            column![
                builtins,
                text("Custom Pattern (L: match, R: action)").size(16),
                editor_dims,
                editor_grid,
                editor_controls,
                user_list,
            ]
            .spacing(10),
        )
        .width(SIDEBAR_WIDTH)
        .height(Fill)
        .into()
    }
}

fn builtin_rule_row(
    toggle: RuleToggle,
    run_label: &'static str,
    on_auto: fn(bool) -> Message,
    on_highlight: fn(bool) -> Message,
    on_run: Message,
) -> Element<'static, Message> {
    row![
        checkbox(toggle.auto).label("Auto").on_toggle(on_auto),
        checkbox(toggle.highlight).label("Highlight").on_toggle(on_highlight),
        button(run_label).on_press(on_run),
    ]
    .spacing(8)
    .align_y(Alignment::Center)
    .into()
}

fn fit_tile_size(dimensions: Dimensions, available: Size) -> f32 {
    let cols = f32::from(dimensions.width().into_inner());
    let rows = f32::from(dimensions.height().into_inner());
    let usable_w = (available.width - TILE_SPACING * (cols - 1.0)).max(1.0);
    let usable_h = (available.height - TILE_SPACING * (rows - 1.0)).max(1.0);
    (usable_w / cols)
        .min(usable_h / rows)
        .clamp(MIN_TILE_SIZE, MAX_TILE_SIZE)
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct HighlightMap {
    matched: BTreeSet<Coord>,
    actions: BTreeMap<Coord, CellAction>,
}

impl HighlightMap {
    fn extend(&mut self, matches: Vec<RuleMatch>) {
        for rule_match in matches {
            self.matched.extend(rule_match.matched_cells);
            for (coord, action) in rule_match.actions {
                self.actions.insert(coord, action);
            }
        }
    }
}

fn board_grid<'a>(
    board: &'a Board,
    outcome: Option<GameOutcome>,
    highlights: &HighlightMap,
    probabilities: &BTreeMap<Coord, f64>,
    tile_size: f32,
) -> Element<'a, Message> {
    let width = usize::from(board.dimensions().width().into_inner());
    let cells: Vec<(Coord, PlayerCell, TrueCell)> = board
        .player_cells()
        .zip(board.true_cells())
        .map(|((coord, player), (_, truth))| (coord, player, truth))
        .collect();

    column(cells.chunks_exact(width).map(|chunk| {
        row(chunk.iter().map(|&(coord, player, truth)| {
            tile_view(
                coord,
                player,
                truth,
                outcome,
                highlights,
                probabilities.get(&coord).copied(),
                tile_size,
            )
        }))
        .spacing(TILE_SPACING)
        .into()
    }))
    .spacing(TILE_SPACING)
    .into()
}

fn tile_view<'a>(
    coord: Coord,
    player: PlayerCell,
    truth: TrueCell,
    outcome: Option<GameOutcome>,
    highlights: &HighlightMap,
    probability: Option<f64>,
    tile_size: f32,
) -> Element<'a, Message> {
    let exploded = matches!(outcome, Some(GameOutcome::Lost { exploded_at }) if exploded_at == coord);
    let reveal_all_mines = matches!(outcome, Some(GameOutcome::Lost { .. })) && matches!(truth, TrueCell::Mine);
    let action_highlight = highlights.actions.get(&coord).copied();
    let is_matched = highlights.matched.contains(&coord);
    let (label, color) = tile_presentation(player, exploded, reveal_all_mines);
    let font_size = (tile_size * 0.46).max(7.0);

    let mut tile_button = button(center(text(label).size(font_size).color_maybe(color)))
        .width(tile_size)
        .height(tile_size)
        .padding(0)
        .style(move |theme: &Theme, status| {
            tile_style(
                theme,
                status,
                player,
                exploded,
                reveal_all_mines,
                action_highlight,
                is_matched,
                probability,
            )
        });

    if outcome.is_none() {
        tile_button = tile_button.on_press(Message::Reveal(coord));
        mouse_area(tile_button).on_right_press(Message::CycleMark(coord)).into()
    } else {
        tile_button.into()
    }
}

fn status_label(status: GameStatus, total_mines: u16) -> String {
    match status {
        GameStatus::Playing {
            remaining_safe_tiles,
            flags_placed,
        } => format!("Flags: {flags_placed}/{total_mines} | Safe left: {remaining_safe_tiles}"),
        GameStatus::Won => String::from("Victory!"),
        GameStatus::Lost { exploded_at } => format!(
            "Boom at ({}, {})",
            exploded_at.x().into_inner(),
            exploded_at.y().into_inner()
        ),
    }
}

fn tile_presentation(cell: PlayerCell, exploded: bool, reveal_mine: bool) -> (&'static str, Option<Color>) {
    if exploded || reveal_mine {
        return ("*", None);
    }

    match cell {
        PlayerCell::Revealed { adjacent_mines } => match adjacent_mines.into_inner() {
            0 => ("", None),
            1 => ("1", Some(count_color(1))),
            2 => ("2", Some(count_color(2))),
            3 => ("3", Some(count_color(3))),
            4 => ("4", Some(count_color(4))),
            5 => ("5", Some(count_color(5))),
            6 => ("6", Some(count_color(6))),
            7 => ("7", Some(count_color(7))),
            _ => ("8", Some(count_color(8))),
        },
        PlayerCell::Unrevealed | PlayerCell::OutOfBounds => ("", None),
        PlayerCell::Question => ("?", None),
        PlayerCell::Flagged => ("F", None),
    }
}

const fn count_color(adjacent_mines: u8) -> Color {
    match adjacent_mines {
        1 => Color::from_rgb(0.20, 0.45, 0.95),
        2 => Color::from_rgb(0.18, 0.62, 0.25),
        3 => Color::from_rgb(0.85, 0.20, 0.20),
        4 => Color::from_rgb(0.45, 0.20, 0.75),
        5 => Color::from_rgb(0.65, 0.18, 0.18),
        6 => Color::from_rgb(0.15, 0.60, 0.65),
        7 => Color::from_rgb(0.20, 0.20, 0.20),
        _ => Color::from_rgb(0.45, 0.45, 0.45),
    }
}

#[allow(clippy::too_many_arguments, reason = "pure tile styling helper")]
fn tile_style(
    theme: &Theme,
    status: button::Status,
    cell: PlayerCell,
    exploded: bool,
    reveal_mine: bool,
    action_highlight: Option<CellAction>,
    is_matched: bool,
    probability: Option<f64>,
) -> button::Style {
    if exploded {
        return button::danger(theme, status);
    }
    if reveal_mine {
        return button::danger(theme, button::Status::Disabled);
    }

    let mut style = match cell {
        PlayerCell::Revealed { .. } => button::subtle(theme, button::Status::Active),
        PlayerCell::Flagged => button::primary(theme, status),
        PlayerCell::Question | PlayerCell::Unrevealed | PlayerCell::OutOfBounds => button::secondary(theme, status),
    };

    if let Some(prob) = probability
        && matches!(cell, PlayerCell::Unrevealed | PlayerCell::Question)
    {
        #[allow(clippy::cast_possible_truncation, reason = "probability is clamped to 0.0..=1.0")]
        let p = prob.clamp(0.0, 1.0) as f32;
        let alpha = if matches!(status, button::Status::Hovered) {
            0.78
        } else {
            0.62
        };
        let (r, g, b) = if p <= 0.5 {
            let t = p * 2.0;
            (0.18 + t * (0.90 - 0.18), 0.72 + t * (0.75 - 0.72), 0.25 - t * 0.10)
        } else {
            let t = (p - 0.5) * 2.0;
            (0.90 - t * 0.05, 0.75 - t * 0.55, 0.15)
        };
        style.background = Some(Background::Color(Color::from_rgba(r, g, b, alpha)));
    }

    if let Some(action) = action_highlight {
        let border_color = match action {
            CellAction::Reveal => Color::from_rgb(0.15, 0.75, 0.30),
            CellAction::SetMark(CellMark::Flagged) => Color::from_rgb(0.95, 0.45, 0.15),
            CellAction::SetMark(CellMark::Question) => Color::from_rgb(0.75, 0.35, 0.90),
            CellAction::SetMark(CellMark::Unmarked) | CellAction::CycleMark => Color::from_rgb(0.30, 0.70, 0.95),
        };
        style.border = Border {
            color: border_color,
            width: 2.5,
            radius: style.border.radius,
        };
        style.background = Some(Background::Color(Color {
            a: 0.22,
            ..border_color
        }));
    } else if is_matched {
        style.border = Border {
            color: Color::from_rgb(0.95, 0.80, 0.20),
            width: 2.0,
            radius: style.border.radius,
        };
    }

    style
}

#[cfg(test)]
mod tests {
    use minysweeper_lib::board::{CoordX, CoordY};

    use super::*;

    fn coord(x: u8, y: u8) -> Coord {
        Coord::builder()
            .x(CoordX::try_new(x).unwrap())
            .y(CoordY::try_new(y).unwrap())
            .build()
    }

    #[test]
    fn test_menu_setup_clamps_mines_and_starts_game() {
        let mut app = Minysweeper::default();
        assert_eq!(app.screen, Screen::Menu);

        app.update(Message::ApplyPreset {
            width: 30,
            height: 16,
            mines: 99,
        });
        assert_eq!(app.setup.width.into_inner(), 30);
        assert_eq!(app.setup.height.into_inner(), 16);
        assert_eq!(app.setup.mine_count, 99);

        app.update(Message::SetWidth(5));
        app.update(Message::SetHeight(5));
        assert_eq!(app.setup.mine_count, 24);

        app.update(Message::StartGame);
        assert!(matches!(app.screen, Screen::Playing { .. }));
    }

    #[test]
    fn test_right_click_cycles_flag_and_question() {
        let mut app = Minysweeper::default();
        app.update(Message::StartGame);
        let target = coord(0, 0);

        app.update(Message::CycleMark(target));
        let Screen::Playing { board } = &app.screen else {
            panic!("expected Playing screen");
        };
        assert_eq!(board.player_cell(target).unwrap(), PlayerCell::Flagged);

        app.update(Message::CycleMark(target));
        let Screen::Playing { board } = &app.screen else {
            panic!("expected Playing screen");
        };
        assert_eq!(board.player_cell(target).unwrap(), PlayerCell::Question);

        app.update(Message::CycleMark(target));
        let Screen::Playing { board } = &app.screen else {
            panic!("expected Playing screen");
        };
        assert_eq!(board.player_cell(target).unwrap(), PlayerCell::Unrevealed);
    }

    #[test]
    fn test_loss_and_victory_transitions_and_return_to_menu() {
        let mut app = Minysweeper::default();
        app.update(Message::ApplyPreset {
            width: 5,
            height: 5,
            mines: 1,
        });
        app.update(Message::StartGame);

        let (safe, mine) = {
            let Screen::Playing { board } = &app.screen else {
                panic!("expected Playing screen");
            };
            let safe = board
                .true_cells()
                .find_map(|(c, cell)| matches!(cell, TrueCell::Safe { .. }).then_some(c))
                .unwrap();
            let mine = board
                .true_cells()
                .find_map(|(c, cell)| matches!(cell, TrueCell::Mine).then_some(c))
                .unwrap();
            (safe, mine)
        };

        app.update(Message::Reveal(safe));
        if matches!(app.screen, Screen::Playing { .. }) {
            app.update(Message::Reveal(mine));
            assert!(matches!(
                app.screen,
                Screen::Finished {
                    outcome: GameOutcome::Lost { exploded_at },
                    ..
                } if exploded_at == mine
            ));
        }

        app.update(Message::ReturnToMenu);
        assert_eq!(app.screen, Screen::Menu);
    }

    #[test]
    fn test_disabling_auto_flood_stops_automatic_expansion() {
        let mut app = Minysweeper::default();
        app.update(Message::ApplyPreset {
            width: 5,
            height: 5,
            mines: 0,
        });
        app.update(Message::ToggleAutoFlood(false));
        app.update(Message::StartGame);
        app.update(Message::Reveal(coord(0, 0)));

        let Screen::Playing { board } = &app.screen else {
            panic!("expected Playing screen when auto flood is disabled");
        };
        assert_eq!(board.player_cell(coord(1, 0)).unwrap(), PlayerCell::Unrevealed);

        // Re-enabling auto flood mid-game immediately completes the flood fill
        app.update(Message::ToggleAutoFlood(true));
        assert!(matches!(
            app.screen,
            Screen::Finished {
                outcome: GameOutcome::Won,
                ..
            }
        ));
    }

    #[test]
    fn test_adding_user_pattern_mid_game_applies_immediately() {
        let mut app = Minysweeper::default();
        app.update(Message::ToggleAutoFlood(false));
        app.update(Message::ToggleAutoFlagMines(false));
        app.update(Message::ToggleAutoChord(false));
        app.update(Message::ApplyPreset {
            width: 5,
            height: 5,
            mines: 1,
        });
        app.update(Message::StartGame);
        // Opening click first so subsequent cells keep their clues
        app.update(Message::Reveal(coord(0, 0)));

        let one_coord = {
            let Screen::Playing { board } = &app.screen else {
                panic!("expected Playing screen");
            };
            board
                .true_cells()
                .find_map(|(c, cell)| {
                    matches!(cell, TrueCell::Safe { adjacent_mines } if adjacent_mines.into_inner() == 1).then_some(c)
                })
                .unwrap()
        };

        app.update(Message::Reveal(one_coord));
        // Default editor pattern is "1." -> Flag '.'; adding it mid-game runs immediately
        app.update(Message::AddUserRule);

        let Screen::Playing { board } = &app.screen else {
            panic!("expected Playing screen");
        };
        assert!(board.player_cells().any(|(_, cell)| cell == PlayerCell::Flagged));
    }

    #[test]
    fn test_auto_flood_expands_zero_region_on_default_board() {
        let mut app = Minysweeper::default();
        app.update(Message::StartGame);

        let zero_coord = {
            let Screen::Playing { board } = &app.screen else {
                panic!("expected Playing screen");
            };
            board
                .true_cells()
                .find_map(|(c, cell)| {
                    matches!(cell, TrueCell::Safe { adjacent_mines } if adjacent_mines.into_inner() == 0).then_some(c)
                })
                .unwrap()
        };

        app.update(Message::Reveal(zero_coord));

        let revealed_count = match &app.screen {
            Screen::Playing { board } | Screen::Finished { board, .. } => board
                .player_cells()
                .filter(|(_, cell)| matches!(cell, PlayerCell::Revealed { .. }))
                .count(),
            Screen::Menu => panic!("unexpected Menu screen"),
        };
        assert!(revealed_count > 1, "expected flood fill to reveal neighbors of 0");
    }
}
