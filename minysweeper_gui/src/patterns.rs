//! Pattern-rule UI metadata, sparse highlight grid, and interactive pattern editor

#[cfg(test)]
use minysweeper_lib::board::Coord;
use minysweeper_lib::{
    board::{Dimensions, MineCount},
    pattern::{
        BuiltinRule, CellPredicate, DynamicPattern, PatternAnchor, PatternDim, PatternRule, RuleAction,
        standard_patterns,
    },
};

/// Single-byte highlight category stored per board cell
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum HighlightKind {
    #[default]
    None,
    Matched,
    Reveal,
    Flag,
    Question,
    Unmark,
}

/// Flat O(1) cell-indexed highlight map populated from sparse engine updates
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct HighlightGrid {
    width: usize,
    cells: Box<[HighlightKind]>,
}

impl HighlightGrid {
    pub(crate) fn clear(&mut self) {
        self.cells.fill(HighlightKind::None);
    }

    pub(crate) fn get_index(&self, index: usize) -> HighlightKind {
        self.cells.get(index).copied().unwrap_or(HighlightKind::None)
    }

    #[cfg(test)]
    pub(crate) fn get(&self, coord: Coord) -> HighlightKind {
        let idx = usize::from(coord.y().into_inner()) * self.width + usize::from(coord.x().into_inner());
        self.get_index(idx)
    }

    pub(crate) fn apply_sparse(&mut self, dimensions: Dimensions, entries: &[(u16, HighlightKind)]) {
        self.resize_for(dimensions);
        self.cells.fill(HighlightKind::None);
        for &(index, kind) in entries {
            if let Some(slot) = self.cells.get_mut(usize::from(index)) {
                *slot = kind;
            }
        }
    }

    fn resize_for(&mut self, dimensions: Dimensions) {
        let width = usize::from(dimensions.width().into_inner());
        let total = usize::from(dimensions.cell_count());
        if self.cells.len() != total {
            self.cells = vec![HighlightKind::None; total].into_boxed_slice();
        }
        self.width = width;
    }
}

/// Live match count badges for built-in and custom rules
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct RuleMatchCounts {
    pub(crate) flood: usize,
    pub(crate) chord: usize,
    pub(crate) flag_mines: usize,
    pub(crate) user: Vec<(usize, usize)>,
}

impl RuleMatchCounts {
    pub(crate) fn count_for(&self, id: usize) -> usize {
        self.user
            .iter()
            .find_map(|&(rule_id, count)| (rule_id == id).then_some(count))
            .unwrap_or(0)
    }

    pub(crate) fn clear(&mut self) {
        self.flood = 0;
        self.chord = 0;
        self.flag_mines = 0;
        self.user.clear();
    }
}

/// Cell predicate token cycled inside the interactive pattern editor
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EditorPredicate {
    Any,
    Unrevealed,
    Flagged,
    Question,
    OutOfBounds,
    WallOrRevealed,
    HiddenClickable,
    AnyHidden,
    AnyRevealed,
    Revealed(u8),
}

impl EditorPredicate {
    pub(crate) const fn next(self) -> Self {
        match self {
            Self::Any => Self::Unrevealed,
            Self::Unrevealed => Self::Flagged,
            Self::Flagged => Self::Question,
            Self::Question => Self::OutOfBounds,
            Self::OutOfBounds => Self::WallOrRevealed,
            Self::WallOrRevealed => Self::HiddenClickable,
            Self::HiddenClickable => Self::AnyHidden,
            Self::AnyHidden => Self::AnyRevealed,
            Self::AnyRevealed => Self::Revealed(0),
            Self::Revealed(n) if n < 8 => Self::Revealed(n + 1),
            Self::Revealed(_) => Self::Any,
        }
    }

    pub(crate) const fn to_predicate(self) -> CellPredicate {
        match self {
            Self::Any => CellPredicate::ANY,
            Self::Unrevealed => CellPredicate::UNREVEALED,
            Self::Flagged => CellPredicate::FLAGGED,
            Self::Question => CellPredicate::QUESTION,
            Self::OutOfBounds => CellPredicate::OUT_OF_BOUNDS,
            Self::WallOrRevealed => CellPredicate::WALL_OR_REVEALED,
            Self::HiddenClickable => CellPredicate::HIDDEN_CLICKABLE,
            Self::AnyHidden => CellPredicate::ANY_HIDDEN,
            Self::AnyRevealed => CellPredicate::ANY_REVEALED,
            Self::Revealed(n) => match MineCount::try_new(n) {
                Ok(count) => CellPredicate::revealed(count),
                Err(_) => CellPredicate::NONE,
            },
        }
    }

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Any => "*",
            Self::Unrevealed => ".",
            Self::Flagged => "F",
            Self::Question => "?",
            Self::OutOfBounds => "#",
            Self::WallOrRevealed => "W",
            Self::HiddenClickable => "C",
            Self::AnyHidden => "H",
            Self::AnyRevealed => "R",
            Self::Revealed(0) => "0",
            Self::Revealed(1) => "1",
            Self::Revealed(2) => "2",
            Self::Revealed(3) => "3",
            Self::Revealed(4) => "4",
            Self::Revealed(5) => "5",
            Self::Revealed(6) => "6",
            Self::Revealed(7) => "7",
            Self::Revealed(_) => "8",
        }
    }
}

pub(crate) const fn next_rule_action(action: Option<RuleAction>) -> Option<RuleAction> {
    match action {
        None => Some(RuleAction::Reveal),
        Some(RuleAction::Reveal) => Some(RuleAction::Flag),
        Some(RuleAction::Flag) => Some(RuleAction::Question),
        Some(RuleAction::Question) => Some(RuleAction::Unmark),
        Some(RuleAction::Unmark) => None,
    }
}

pub(crate) const fn rule_action_tag(action: Option<RuleAction>) -> &'static str {
    match action {
        None => "",
        Some(RuleAction::Reveal) => "R",
        Some(RuleAction::Flag) => "F",
        Some(RuleAction::Question) => "?",
        Some(RuleAction::Unmark) => "U",
    }
}

/// Copyable pattern-editor snapshot sent to the engine thread for rule compilation
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct EditorDraft {
    pub(crate) width: PatternDim,
    pub(crate) height: PatternDim,
    pub(crate) predicates: [[EditorPredicate; 7]; 7],
    pub(crate) actions: [[Option<RuleAction>; 7]; 7],
}

impl EditorDraft {
    pub(crate) fn has_actions(self) -> bool {
        let width_usize = usize::from(self.width.into_inner());
        let height_usize = usize::from(self.height.into_inner());
        self.actions[..height_usize]
            .iter()
            .any(|row| row[..width_usize].iter().any(Option::is_some))
    }

    pub(crate) fn build_rule(self, name: impl Into<String>) -> Option<PatternRule> {
        let width_usize = usize::from(self.width.into_inner());
        let height_usize = usize::from(self.height.into_inner());
        let mut cells = [[CellPredicate::ANY; 7]; 7];
        for (y, row) in self.predicates.iter().enumerate().take(height_usize) {
            for (x, pred) in row.iter().enumerate().take(width_usize) {
                cells[y][x] = pred.to_predicate();
            }
        }
        let pattern = DynamicPattern::new(self.width, self.height, PatternAnchor::new(0, 0), cells).ok()?;
        PatternRule::new(name, pattern, self.actions).ok()
    }
}

/// Interactive `1..=7 × 1..=7` rule editor state
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PatternEditor {
    pub(crate) width: PatternDim,
    pub(crate) height: PatternDim,
    pub(crate) predicates: [[EditorPredicate; 7]; 7],
    pub(crate) actions: [[Option<RuleAction>; 7]; 7],
    pub(crate) preview: bool,
}

impl Default for PatternEditor {
    fn default() -> Self {
        let mut predicates = [[EditorPredicate::Any; 7]; 7];
        let mut actions = [[None; 7]; 7];
        predicates[0][0] = EditorPredicate::Revealed(1);
        predicates[0][1] = EditorPredicate::Unrevealed;
        actions[0][1] = Some(RuleAction::Flag);
        Self {
            width: PatternDim::try_new(2).expect("2 in 1..=7"),
            height: PatternDim::try_new(1).expect("1 in 1..=7"),
            predicates,
            actions,
            preview: false,
        }
    }
}

impl PatternEditor {
    pub(crate) fn clear(&mut self) {
        self.predicates = [[EditorPredicate::Any; 7]; 7];
        self.actions = [[None; 7]; 7];
    }

    pub(crate) const fn draft(&self) -> EditorDraft {
        EditorDraft {
            width: self.width,
            height: self.height,
            predicates: self.predicates,
            actions: self.actions,
        }
    }

    pub(crate) fn has_actions(&self) -> bool {
        self.draft().has_actions()
    }
}

/// Lightweight UI metadata for a compiled rule living on the engine thread
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UserRuleSummary {
    pub(crate) id: usize,
    pub(crate) name: Box<str>,
    pub(crate) auto: bool,
    pub(crate) highlight: bool,
}

pub(crate) fn standard_rule_summaries() -> Vec<UserRuleSummary> {
    standard_patterns()
        .into_iter()
        .enumerate()
        .map(|(index, rule)| UserRuleSummary {
            id: index + 1,
            name: Box::from(rule.name()),
            auto: false,
            highlight: false,
        })
        .collect()
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct RuleToggle {
    pub(crate) auto: bool,
    pub(crate) highlight: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct BuiltinSettings {
    pub(crate) flood: RuleToggle,
    pub(crate) chord: RuleToggle,
    pub(crate) flag_mines: RuleToggle,
}

impl BuiltinSettings {
    pub(crate) const fn get(self, rule: BuiltinRule) -> RuleToggle {
        match rule {
            BuiltinRule::FloodFill => self.flood,
            BuiltinRule::Chord => self.chord,
            BuiltinRule::FlagClearMines => self.flag_mines,
        }
    }

    pub(crate) const fn get_mut(&mut self, rule: BuiltinRule) -> &mut RuleToggle {
        match rule {
            BuiltinRule::FloodFill => &mut self.flood,
            BuiltinRule::Chord => &mut self.chord,
            BuiltinRule::FlagClearMines => &mut self.flag_mines,
        }
    }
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
