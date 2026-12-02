//! System theme integration, compact semantic palette, and WCAG-checked board colors

#[cfg(any(target_os = "linux", test))]
use std::collections::BTreeMap;
#[cfg(target_os = "linux")]
use std::{env, fs, path::PathBuf};

use gpui::{Hsla, Rgba, WindowAppearance};
#[cfg(feature = "pattern")]
use minysweeper_lib::pattern::RuleAction;

#[cfg(feature = "pattern")]
use crate::patterns::HighlightKind;

/// Requested light/dark appearance mode
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ThemeMode {
    Light,
    Dark,
}

impl From<WindowAppearance> for ThemeMode {
    fn from(appearance: WindowAppearance) -> Self {
        match appearance {
            WindowAppearance::Light | WindowAppearance::VibrantLight => Self::Light,
            WindowAppearance::Dark | WindowAppearance::VibrantDark => Self::Dark,
        }
    }
}

/// Six-color base palette used to derive full UI and board styling
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Palette {
    pub(crate) background: Rgba,
    pub(crate) text: Rgba,
    pub(crate) primary: Rgba,
    pub(crate) success: Rgba,
    pub(crate) warning: Rgba,
    pub(crate) danger: Rgba,
}

impl Palette {
    pub(crate) const LIGHT: Self = Self {
        background: rgba8(245, 246, 248, 255),
        text: rgba8(28, 32, 38, 255),
        primary: rgba8(37, 99, 235, 255),
        success: rgba8(22, 163, 74, 255),
        warning: rgba8(217, 119, 6, 255),
        danger: rgba8(220, 38, 38, 255),
    };

    pub(crate) const DARK: Self = Self {
        background: rgba8(30, 32, 38, 255),
        text: rgba8(236, 240, 244, 255),
        primary: rgba8(96, 165, 250, 255),
        success: rgba8(74, 222, 128, 255),
        warning: rgba8(251, 191, 36, 255),
        danger: rgba8(248, 113, 113, 255),
    };
}

/// Compact `Copy`-cheap color tokens for application chrome and Minesweeper tiles
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct AppTheme {
    pub(crate) is_dark: bool,
    pub(crate) surface: Hsla,
    pub(crate) panel: Hsla,
    pub(crate) recessed: Hsla,
    pub(crate) tile: Hsla,
    pub(crate) tile_hover: Hsla,
    pub(crate) tile_press: Hsla,
    pub(crate) border: Hsla,
    pub(crate) text: Hsla,
    pub(crate) muted: Hsla,
    pub(crate) primary: Hsla,
    pub(crate) secondary: Hsla,
    pub(crate) success: Hsla,
    pub(crate) warning: Hsla,
    pub(crate) danger: Hsla,
}

impl AppTheme {
    pub(crate) fn light() -> Self {
        Self::from_palette(Palette::LIGHT)
    }

    pub(crate) fn dark() -> Self {
        Self::from_palette(Palette::DARK)
    }

    pub(crate) fn for_appearance(appearance: WindowAppearance) -> Self {
        let mode = ThemeMode::from(appearance);
        #[cfg(target_os = "linux")]
        if let Some(theme) = detect_linux_system_theme(mode) {
            return theme;
        }
        match mode {
            ThemeMode::Light => Self::light(),
            ThemeMode::Dark => Self::dark(),
        }
    }

    pub(crate) fn from_palette(palette: Palette) -> Self {
        let dark = is_dark_rgba(palette.background);
        let bg = palette.background;
        let fg = palette.text;

        let (panel, recessed, tile_press, tile, tile_hover, border) = if dark {
            (
                mix_rgba(bg, fg, 0.055),
                mix_rgba(bg, fg, 0.095),
                mix_rgba(bg, fg, 0.13),
                mix_rgba(bg, fg, 0.175),
                mix_rgba(bg, fg, 0.235),
                mix_rgba(bg, fg, 0.32),
            )
        } else {
            (
                mix_rgba(bg, rgba8(255, 255, 255, 255), 0.55),
                mix_rgba(bg, fg, 0.055),
                mix_rgba(bg, fg, 0.095),
                mix_rgba(bg, fg, 0.135),
                mix_rgba(bg, fg, 0.195),
                mix_rgba(bg, fg, 0.28),
            )
        };

        Self {
            is_dark: dark,
            surface: bg.into(),
            panel: panel.into(),
            recessed: recessed.into(),
            tile: tile.into(),
            tile_hover: tile_hover.into(),
            tile_press: tile_press.into(),
            border: border.into(),
            text: readable_rgba(bg, fg).into(),
            muted: mix_rgba(fg, bg, 0.34).into(),
            primary: palette.primary.into(),
            secondary: mix_rgba(bg, fg, if dark { 0.42 } else { 0.48 }).into(),
            success: palette.success.into(),
            warning: palette.warning.into(),
            danger: palette.danger.into(),
        }
    }

    /// Soft surface tinted with a semantic accent (for pills and status banners)
    pub(crate) fn soft_tint(self, accent: Hsla) -> Hsla {
        mix_hsla(self.surface, accent, if self.is_dark { 0.26 } else { 0.16 })
    }

    /// Strengthened semantic accent for active borders and pressed buttons
    pub(crate) fn strong_tint(self, accent: Hsla) -> Hsla {
        mix_hsla(accent, self.text, if self.is_dark { 0.20 } else { 0.22 })
    }

    /// Readable foreground over any background derived from this theme
    pub(crate) fn text_on(self, background: Hsla) -> Hsla {
        readable_hsla(background, self.text)
    }

    /// Recessed border color separating revealed tiles
    pub(crate) fn tile_revealed_border_color(self) -> Hsla {
        mix_hsla(self.surface, self.tile, 0.45)
    }

    /// Interactive unrevealed tile fill color for hover, press, and chord preview states
    pub(crate) const fn tile_interactive_color(
        self,
        is_hovered: bool,
        is_pressed: bool,
        is_chord_neighbor: bool,
    ) -> Hsla {
        if is_chord_neighbor {
            self.recessed
        } else if is_pressed {
            self.tile_press
        } else if is_hovered {
            self.tile_hover
        } else {
            self.tile
        }
    }

    /// Theme-derived readable clue color for digits `1..=8`
    pub(crate) fn clue_number_color(self, clue: u8) -> Hsla {
        let raw = match clue {
            1 => self.primary,
            2 => self.success,
            3 => self.danger,
            4 => self.strong_tint(self.primary),
            5 => self.strong_tint(self.danger),
            6 => mix_hsla(self.primary, self.success, 0.5),
            7 => self.warning,
            _ => self.secondary,
        };
        readable_hsla(self.surface, raw)
    }

    /// Accent border/tint color for pattern highlights from the active theme
    #[cfg(feature = "pattern")]
    pub(crate) fn highlight_accent(self, kind: HighlightKind) -> Hsla {
        match kind {
            HighlightKind::Matched => self.warning,
            HighlightKind::Reveal => self.success,
            HighlightKind::Flag => self.danger,
            HighlightKind::Question => self.primary,
            HighlightKind::Unmark => self.secondary,
            HighlightKind::None => gpui::transparent_black(),
        }
    }

    /// Probability heatmap background interpolated between theme semantic colors
    #[cfg(feature = "solver")]
    pub(crate) fn probability_tile_color(self, base_bg: Hsla, probability: f64, hovered: bool) -> Hsla {
        #[allow(clippy::cast_possible_truncation, reason = "probability is clamped to 0.0..=1.0")]
        let prob = probability.clamp(0.0, 1.0) as f32;
        let tint = if prob <= 0.5 {
            mix_hsla(self.success, self.warning, prob * 2.0)
        } else {
            mix_hsla(self.warning, self.danger, (prob - 0.5) * 2.0)
        };
        mix_hsla(base_bg, tint, if hovered { 0.72 } else { 0.58 })
    }

    /// Semantic fill, border, border width, and label colors for a pattern editor tile
    #[cfg(feature = "pattern")]
    pub(crate) fn editor_tile_colors(self, action: Option<RuleAction>, is_wildcard: bool) -> (Hsla, Hsla, f32, Hsla) {
        let surface = if is_wildcard { self.panel } else { self.tile };

        let (bg, border, width) = match action {
            Some(RuleAction::Reveal) => (mix_hsla(surface, self.success, 0.24), self.success, 1.5),
            Some(RuleAction::Flag) => (mix_hsla(surface, self.danger, 0.24), self.danger, 1.5),
            Some(RuleAction::Question) => (mix_hsla(surface, self.primary, 0.24), self.primary, 1.5),
            Some(RuleAction::Unmark) => (mix_hsla(surface, self.secondary, 0.24), self.secondary, 1.5),
            None => (surface, self.border, 1.0),
        };
        (bg, border, width, self.text_on(bg))
    }
}

/// Blends two [`Hsla`] colors in sRGB space by `factor` in `0.0..=1.0`
pub(crate) fn mix_hsla(first: Hsla, second: Hsla, factor: f32) -> Hsla {
    mix_rgba(first.to_rgb(), second.to_rgb(), factor).into()
}

/// Adjusts `preferred` foreground against `background` until WCAG contrast is readable
pub(crate) fn readable_hsla(background: Hsla, preferred: Hsla) -> Hsla {
    readable_rgba(background.to_rgb(), preferred.to_rgb()).into()
}

const fn rgba8(r: u8, g: u8, b: u8, a: u8) -> Rgba {
    Rgba {
        r: r as f32 / 255.0,
        g: g as f32 / 255.0,
        b: b as f32 / 255.0,
        a: a as f32 / 255.0,
    }
}

fn mix_rgba(first: Rgba, second: Rgba, factor: f32) -> Rgba {
    let t = factor.clamp(0.0, 1.0);
    let inv = 1.0 - t;
    Rgba {
        r: first.r * inv + second.r * t,
        g: first.g * inv + second.g * t,
        b: first.b * inv + second.b * t,
        a: first.a * inv + second.a * t,
    }
}

fn relative_luminance(color: Rgba) -> f32 {
    fn channel(value: f32) -> f32 {
        let clamped = value.clamp(0.0, 1.0);
        if clamped <= 0.04045 {
            clamped / 12.92
        } else {
            ((clamped + 0.055) / 1.055).powf(2.4)
        }
    }
    0.2126 * channel(color.r) + 0.7152 * channel(color.g) + 0.0722 * channel(color.b)
}

fn contrast_ratio(first: Rgba, second: Rgba) -> f32 {
    let lum_a = relative_luminance(first);
    let lum_b = relative_luminance(second);
    let (lighter, darker) = if lum_a >= lum_b { (lum_a, lum_b) } else { (lum_b, lum_a) };
    (lighter + 0.05) / (darker + 0.05)
}

fn is_dark_rgba(color: Rgba) -> bool {
    relative_luminance(color) < 0.179
}

fn readable_rgba(background: Rgba, preferred: Rgba) -> Rgba {
    const MIN_CONTRAST: f32 = 4.5;
    if contrast_ratio(background, preferred) >= MIN_CONTRAST {
        return preferred;
    }

    let white = rgba8(255, 255, 255, 255);
    let black = rgba8(12, 14, 18, 255);
    let target = if contrast_ratio(background, white) >= contrast_ratio(background, black) {
        white
    } else {
        black
    };

    for step in 1u8..=10 {
        let candidate = mix_rgba(preferred, target, f32::from(step) / 10.0);
        if contrast_ratio(background, candidate) >= MIN_CONTRAST {
            return candidate;
        }
    }
    target
}

/// Reads the Linux desktop color palette from KDE or GTK configuration, falling back to `None`
#[cfg(target_os = "linux")]
pub(crate) fn detect_linux_system_theme(mode: ThemeMode) -> Option<AppTheme> {
    let config_dir = linux_config_dir()?;
    let prefer_kde = env::var_os("KDE_FULL_SESSION").is_some()
        || env::var("XDG_CURRENT_DESKTOP").is_ok_and(|desktop| desktop.to_ascii_lowercase().contains("kde"));

    let candidates: [&str; 3] = if prefer_kde {
        ["kdeglobals", "gtk-4.0/gtk.css", "gtk-3.0/gtk.css"]
    } else {
        ["gtk-4.0/gtk.css", "gtk-3.0/gtk.css", "kdeglobals"]
    };

    for relative in candidates {
        let Ok(contents) = fs::read_to_string(config_dir.join(relative)) else {
            continue;
        };
        let parsed = if relative == "kdeglobals" {
            parse_kdeglobals(&contents)
        } else {
            parse_gtk_css(&contents)
        };
        if let Some(theme) = parsed.and_then(|palette| palette.into_theme(mode)) {
            return Some(theme);
        }
    }

    None
}

#[cfg(target_os = "linux")]
fn linux_config_dir() -> Option<PathBuf> {
    if let Some(xdg) = env::var_os("XDG_CONFIG_HOME")
        && !xdg.is_empty()
    {
        return Some(PathBuf::from(xdg));
    }
    env::var_os("HOME")
        .filter(|home| !home.is_empty())
        .map(|home| PathBuf::from(home).join(".config"))
}

#[cfg(any(target_os = "linux", test))]
#[derive(Debug, Default, Clone, Copy, PartialEq)]
struct PartialPalette {
    background: Option<Rgba>,
    text: Option<Rgba>,
    primary: Option<Rgba>,
    success: Option<Rgba>,
    warning: Option<Rgba>,
    danger: Option<Rgba>,
}

#[cfg(any(target_os = "linux", test))]
impl PartialPalette {
    fn into_theme(self, mode: ThemeMode) -> Option<AppTheme> {
        let background = self.background?;
        let text = self.text?;
        let dark = is_dark_rgba(background);
        if matches!((mode, dark), (ThemeMode::Light, true) | (ThemeMode::Dark, false)) {
            return None;
        }
        let fallback = if dark { Palette::DARK } else { Palette::LIGHT };
        Some(AppTheme::from_palette(Palette {
            background,
            text,
            primary: self.primary.unwrap_or(fallback.primary),
            success: self.success.unwrap_or(fallback.success),
            warning: self.warning.unwrap_or(fallback.warning),
            danger: self.danger.unwrap_or(fallback.danger),
        }))
    }
}

#[cfg(any(target_os = "linux", test))]
fn parse_kdeglobals(contents: &str) -> Option<PartialPalette> {
    let mut partial = PartialPalette::default();
    let mut section = "";

    for line in contents.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with(';') {
            continue;
        }
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            section = trimmed;
            continue;
        }
        let Some((raw_key, raw_value)) = trimmed.split_once('=') else {
            continue;
        };
        let key = raw_key.trim();
        let value = raw_value.trim();

        match section {
            "[Colors:Window]" => match key {
                "BackgroundNormal" => partial.background = parse_rgb_triplet(value),
                "ForegroundNormal" => partial.text = parse_rgb_triplet(value),
                "ForegroundPositive" => partial.success = parse_rgb_triplet(value),
                "ForegroundNeutral" => partial.warning = parse_rgb_triplet(value),
                "ForegroundNegative" => partial.danger = parse_rgb_triplet(value),
                _ => {}
            },
            "[Colors:Selection]" if key == "BackgroundNormal" && partial.primary.is_none() => {
                partial.primary = parse_rgb_triplet(value);
            }
            "[General]" if key == "AccentColor" => {
                partial.primary = parse_rgb_triplet(value)
                    .or_else(|| parse_css_color(value))
                    .or(partial.primary);
            }
            _ => {}
        }
    }

    (partial.background.is_some() && partial.text.is_some()).then_some(partial)
}

#[cfg(any(target_os = "linux", test))]
fn parse_rgb_triplet(value: &str) -> Option<Rgba> {
    let mut parts = value.split(',').map(|part| part.trim().parse::<u8>().ok());
    let r = parts.next()??;
    let g = parts.next()??;
    let b = parts.next()??;
    let a = match parts.next() {
        Some(alpha_opt) => alpha_opt?,
        None => 255,
    };
    if parts.next().is_some() {
        return None;
    }
    Some(rgba8(r, g, b, a))
}

#[cfg(any(target_os = "linux", test))]
fn parse_gtk_css(contents: &str) -> Option<PartialPalette> {
    let mut defs = BTreeMap::new();

    for line in contents.lines() {
        let trimmed = line.trim();
        let Some(rest) = trimmed.strip_prefix("@define-color") else {
            continue;
        };
        if !rest.starts_with(char::is_whitespace) {
            continue;
        }
        let Some(stmt) = rest.split(';').next().map(str::trim) else {
            continue;
        };
        let Some((name, value)) = split_whitespace_once(stmt) else {
            continue;
        };
        defs.insert(name, value.trim());
    }

    let partial = PartialPalette {
        background: resolve_gtk_color(&defs, &["window_bg_color", "theme_bg_color"]),
        text: resolve_gtk_color(&defs, &["window_fg_color", "theme_fg_color"]),
        primary: resolve_gtk_color(&defs, &["accent_bg_color", "accent_color", "theme_selected_bg_color"]),
        success: resolve_gtk_color(&defs, &["success_bg_color", "success_color"]),
        warning: resolve_gtk_color(&defs, &["warning_bg_color", "warning_color"]),
        danger: resolve_gtk_color(
            &defs,
            &[
                "error_bg_color",
                "error_color",
                "destructive_bg_color",
                "destructive_color",
            ],
        ),
    };

    (partial.background.is_some() && partial.text.is_some()).then_some(partial)
}

#[cfg(any(target_os = "linux", test))]
fn split_whitespace_once(input: &str) -> Option<(&str, &str)> {
    let trimmed = input.trim_start();
    let idx = trimmed.find(char::is_whitespace)?;
    let (head, tail) = trimmed.split_at(idx);
    Some((head, tail.trim_start()))
}

#[cfg(any(target_os = "linux", test))]
fn resolve_gtk_color(defs: &BTreeMap<&str, &str>, keys: &[&str]) -> Option<Rgba> {
    for &key in keys {
        let Some(&initial) = defs.get(key) else {
            continue;
        };
        let mut expr = initial.trim();
        for _ in 0..5 {
            if let Some(target) = expr.strip_prefix('@') {
                let Some(&next) = defs.get(target.trim()) else {
                    break;
                };
                expr = next.trim();
            } else if let Some(color) = parse_css_color(expr) {
                return Some(color);
            } else {
                break;
            }
        }
    }
    None
}

#[cfg(any(target_os = "linux", test))]
fn parse_css_color(expr: &str) -> Option<Rgba> {
    let trimmed = expr.trim();
    if let Some(hex) = trimmed.strip_prefix('#') {
        return parse_hex_color(hex);
    }
    if let Some(inner) = trimmed.strip_prefix("rgb(").and_then(|s| s.strip_suffix(')')) {
        let mut parts = inner.split(',').map(|part| part.trim().parse::<u8>().ok());
        let r = parts.next()??;
        let g = parts.next()??;
        let b = parts.next()??;
        if parts.next().is_some() {
            return None;
        }
        return Some(rgba8(r, g, b, 255));
    }
    if let Some(inner) = trimmed.strip_prefix("rgba(").and_then(|s| s.strip_suffix(')')) {
        let mut parts = inner.split(',').map(str::trim);
        let r = parts.next()?.parse::<u8>().ok()?;
        let g = parts.next()?.parse::<u8>().ok()?;
        let b = parts.next()?.parse::<u8>().ok()?;
        let raw_alpha = parts.next()?.parse::<f32>().ok()?;
        if !raw_alpha.is_finite() {
            return None;
        }
        let a = raw_alpha.clamp(0.0, 1.0);
        if parts.next().is_some() {
            return None;
        }
        return Some(Rgba {
            r: f32::from(r) / 255.0,
            g: f32::from(g) / 255.0,
            b: f32::from(b) / 255.0,
            a,
        });
    }
    None
}

#[cfg(any(target_os = "linux", test))]
fn parse_hex_color(hex: &str) -> Option<Rgba> {
    let bytes = hex.as_bytes();
    match bytes.len() {
        3 | 4 => {
            let r = hex_nibble(bytes[0])? * 17;
            let g = hex_nibble(bytes[1])? * 17;
            let b = hex_nibble(bytes[2])? * 17;
            let a = if bytes.len() == 4 {
                hex_nibble(bytes[3])? * 17
            } else {
                255
            };
            Some(rgba8(r, g, b, a))
        }
        6 | 8 => {
            let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
            let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
            let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
            let a = if bytes.len() == 8 {
                u8::from_str_radix(&hex[6..8], 16).ok()?
            } else {
                255
            };
            Some(rgba8(r, g, b, a))
        }
        _ => None,
    }
}

#[cfg(any(target_os = "linux", test))]
const fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_kdeglobals_extracts_window_and_accent_colors() {
        let kde = "
[Colors:Window]
BackgroundNormal=30,32,36
ForegroundNormal=238,240,242
ForegroundPositive=40,180,99
ForegroundNeutral=240,173,78
ForegroundNegative=220,53,69

[Colors:Selection]
BackgroundNormal=61,174,233

[General]
AccentColor=120,90,240
";
        let partial = parse_kdeglobals(kde).expect("valid kdeglobals");
        assert_eq!(partial.background, Some(rgba8(30, 32, 36, 255)));
        assert_eq!(partial.text, Some(rgba8(238, 240, 242, 255)));
        assert_eq!(partial.primary, Some(rgba8(120, 90, 240, 255)));
        assert_eq!(partial.success, Some(rgba8(40, 180, 99, 255)));
        assert_eq!(partial.warning, Some(rgba8(240, 173, 78, 255)));
        assert_eq!(partial.danger, Some(rgba8(220, 53, 69, 255)));

        assert!(partial.into_theme(ThemeMode::Dark).is_some());
        assert!(partial.into_theme(ThemeMode::Light).is_none());
    }

    #[test]
    fn test_parse_gtk_css_resolves_references_hex_and_rgba() {
        let css = "
@define-color base_bg #fafafa;
@define-color window_bg_color @base_bg;
@define-color window_fg_color #222;
@define-color accent_color rgb(53, 132, 228);
@define-color error_color rgba(224, 27, 36, 1.0);
";
        let partial = parse_gtk_css(css).expect("valid gtk css");
        assert_eq!(partial.background, Some(rgba8(0xfa, 0xfa, 0xfa, 255)));
        assert_eq!(partial.text, Some(rgba8(0x22, 0x22, 0x22, 255)));
        assert_eq!(partial.primary, Some(rgba8(53, 132, 228, 255)));
        assert_eq!(partial.danger, Some(rgba8(224, 27, 36, 255)));

        assert!(partial.into_theme(ThemeMode::Light).is_some());
        assert!(partial.into_theme(ThemeMode::Dark).is_none());
    }

    #[test]
    fn test_theme_derived_clues_and_probabilities_are_readable() {
        for theme in [AppTheme::light(), AppTheme::dark()] {
            let revealed = theme.surface.to_rgb();
            for clue in 1..=8 {
                let color = theme.clue_number_color(clue).to_rgb();
                assert!(contrast_ratio(revealed, color) >= 4.5);
            }

            #[cfg(feature = "solver")]
            {
                let bg = theme.probability_tile_color(theme.tile, 0.5, false);
                let fg = theme.text_on(bg);
                assert!(contrast_ratio(bg.to_rgb(), fg.to_rgb()) >= 4.5);
            }
        }
    }

    #[test]
    fn test_parse_css_rejects_nan_alpha_and_kde_accepts_hex_accent() {
        assert_eq!(parse_css_color("rgba(10, 20, 30, NaN)"), None);
        assert_eq!(parse_css_color("rgba(10, 20, 30, inf)"), None);

        let kde = "
[Colors:Window]
BackgroundNormal=30,32,36
ForegroundNormal=238,240,242

[General]
AccentColor=#3daee9
";
        let partial = parse_kdeglobals(kde).expect("valid kdeglobals with hex accent");
        assert_eq!(partial.primary, Some(rgba8(0x3d, 0xae, 0xe9, 255)));
    }
}
