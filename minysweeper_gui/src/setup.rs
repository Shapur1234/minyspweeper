//! Board dimensions, preset configurations, and mine-density helpers

use minysweeper_lib::board::{BoardHeight, BoardWidth, Dimensions};

/// Standard Minesweeper difficulty presets
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Preset {
    Beginner,
    Intermediate,
    Expert,
}

impl Preset {
    pub(crate) const ALL: [Self; 3] = [Self::Beginner, Self::Intermediate, Self::Expert];

    pub(crate) const fn spec(self) -> (u8, u8, u16) {
        match self {
            Self::Beginner => (9, 9, 10),
            Self::Intermediate => (16, 16, 40),
            Self::Expert => (30, 16, 99),
        }
    }

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Beginner => "Beginner (9×9, 10)",
            Self::Intermediate => "Intermediate (16×16, 40)",
            Self::Expert => "Expert (30×16, 99)",
        }
    }
}

/// Configurable board setup edited on the main menu
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct GameSetup {
    pub(crate) width: BoardWidth,
    pub(crate) height: BoardHeight,
    pub(crate) mine_count: u16,
}

impl Default for GameSetup {
    fn default() -> Self {
        Self {
            width: BoardWidth::default(),
            height: BoardHeight::default(),
            mine_count: 10,
        }
    }
}

impl GameSetup {
    pub(crate) fn dimensions(self) -> Dimensions {
        Dimensions::builder().width(self.width).height(self.height).build()
    }

    pub(crate) const fn cell_count(self) -> u16 {
        let width = u16::from_le_bytes([self.width.into_inner(), 0]);
        let height = u16::from_le_bytes([self.height.into_inner(), 0]);
        width * height
    }

    pub(crate) const fn max_mines(self) -> u16 {
        self.cell_count().saturating_sub(1)
    }

    pub(crate) fn clamp_mines(&mut self) {
        self.mine_count = self.mine_count.min(self.max_mines());
    }

    pub(crate) fn apply_preset(&mut self, preset: Preset) {
        let (width, height, mines) = preset.spec();
        if let (Ok(width), Ok(height)) = (BoardWidth::try_new(width), BoardHeight::try_new(height)) {
            self.width = width;
            self.height = height;
            self.mine_count = mines;
            self.clamp_mines();
        }
    }

    pub(crate) fn active_preset(self) -> Option<Preset> {
        let current = (self.width.into_inner(), self.height.into_inner(), self.mine_count);
        Preset::ALL.into_iter().find(|preset| preset.spec() == current)
    }

    pub(crate) fn mine_density(self) -> f32 {
        f32::from(self.mine_count) / f32::from(self.cell_count())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_presets_clamping_and_density() {
        let mut setup = GameSetup::default();
        assert_eq!(setup.active_preset(), Some(Preset::Beginner));
        assert_eq!(setup.cell_count(), 81);
        assert_eq!(setup.max_mines(), 80);

        setup.apply_preset(Preset::Expert);
        assert_eq!(setup.active_preset(), Some(Preset::Expert));
        assert_eq!(setup.cell_count(), 480);

        setup.width = BoardWidth::try_new(5).unwrap();
        setup.height = BoardHeight::try_new(5).unwrap();
        setup.clamp_mines();
        assert_eq!(setup.mine_count, 24);
        assert!((setup.mine_density() - (24.0 / 25.0)).abs() < 1e-6);
        assert_eq!(setup.active_preset(), None);
    }
}
