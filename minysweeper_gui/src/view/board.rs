//! Zero-copy GPU-accelerated [`BoardElement`] rendering up to `50 × 50` tiles in one draw pass

use std::{cell::RefCell, panic, rc::Rc};

use gpui::{
    App, BorderStyle, Bounds, BoxShadow, Corners, CursorStyle, DispatchPhase, Edges, Element, ElementId, Entity, Font,
    FontWeight, GlobalElementId, Hitbox, HitboxBehavior, Hsla, InspectorElementId, LayoutId, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, SharedString, Style, TextAlign, TextRun, Window,
    point, px, quad, relative, size,
};
use minysweeper_lib::board::{Coord, CoordX, CoordY, Dimensions};

#[cfg(feature = "solver")]
use crate::app::{format_probability, probability_display_percent};
#[cfg(feature = "pattern")]
use crate::patterns::HighlightKind;
use crate::{
    app::{Message, Screen},
    engine::{BoardView, TileVisual},
    theme::{AppTheme, mix_hsla, readable_hsla},
    view::{
        MinysweeperView,
        icons::{draw_flag, draw_mine, draw_question, draw_wrong_flag},
    },
};

const MIN_TILE_SIZE: f32 = 6.0;
const MAX_TILE_SIZE: f32 = 40.0;
const FRAME_PADDING: f32 = 10.0;

/// Persistent pointer interaction state for the Minesweeper board across frames
#[derive(Debug, Default)]
pub(crate) struct BoardInteractionState {
    pub(crate) hovered: Option<Coord>,
    pub(crate) pressed: Option<(Coord, MouseButton)>,
}

impl BoardInteractionState {
    pub(crate) fn clear(&mut self) {
        self.hovered = None;
        self.pressed = None;
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct GridGeometry {
    dimensions: Dimensions,
    tile_size: f32,
    gap: f32,
    origin_x: f32,
    origin_y: f32,
    frame_bounds: Bounds<Pixels>,
}

impl GridGeometry {
    fn fit(dimensions: Dimensions, bounds: Bounds<Pixels>) -> Self {
        let cols = f32::from(dimensions.width().into_inner());
        let rows = f32::from(dimensions.height().into_inner());
        let bounds_w = f32::from(bounds.size.width);
        let bounds_h = f32::from(bounds.size.height);
        let usable_w = (bounds_w - FRAME_PADDING * 2.0).max(1.0);
        let usable_h = (bounds_h - FRAME_PADDING * 2.0).max(1.0);
        let approx_tile = (usable_w / cols).min(usable_h / rows);
        let gap = if approx_tile >= 18.0 { 2.0 } else { 1.0 };

        let raw_tile = (((usable_w - gap * (cols - 1.0)) / cols).min((usable_h - gap * (rows - 1.0)) / rows))
            .clamp(MIN_TILE_SIZE, MAX_TILE_SIZE);
        // Snap tile size to whole pixels when comfortable so gaps and borders remain uniform
        let tile_size = if raw_tile >= 10.0 { raw_tile.floor() } else { raw_tile };

        let grid_w = cols * tile_size + gap * (cols - 1.0);
        let grid_h = rows * tile_size + gap * (rows - 1.0);
        let frame_w = grid_w + FRAME_PADDING * 2.0;
        let frame_h = grid_h + FRAME_PADDING * 2.0;
        let frame_x = (f32::from(bounds.origin.x) + ((bounds_w - frame_w) * 0.5).max(0.0)).round();
        let frame_y = (f32::from(bounds.origin.y) + ((bounds_h - frame_h) * 0.5).max(0.0)).round();

        Self {
            dimensions,
            tile_size,
            gap,
            origin_x: frame_x + FRAME_PADDING,
            origin_y: frame_y + FRAME_PADDING,
            frame_bounds: Bounds::new(point(px(frame_x), px(frame_y)), size(px(frame_w), px(frame_h))),
        }
    }

    fn tile_bounds(self, x: u8, y: u8) -> Bounds<Pixels> {
        let step = self.tile_size + self.gap;
        Bounds::new(
            point(
                px(self.origin_x + f32::from(x) * step),
                px(self.origin_y + f32::from(y) * step),
            ),
            size(px(self.tile_size), px(self.tile_size)),
        )
    }

    fn coord_at(self, pos: Point<Pixels>) -> Option<Coord> {
        let dx = f32::from(pos.x) - self.origin_x;
        let dy = f32::from(pos.y) - self.origin_y;
        if dx < 0.0 || dy < 0.0 {
            return None;
        }
        let step = self.tile_size + self.gap;
        let col_f = (dx / step).floor();
        let row_f = (dy / step).floor();
        if (dx - col_f * step) > self.tile_size || (dy - row_f * step) > self.tile_size {
            return None;
        }
        if col_f < 0.0 || row_f < 0.0 {
            return None;
        }
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "bounded by 50")]
        let (col, row) = (col_f as u16, row_f as u16);
        let width = u16::from(self.dimensions.width().into_inner());
        let height = u16::from(self.dimensions.height().into_inner());
        if col >= width || row >= height {
            return None;
        }
        let cx = CoordX::try_new(u8::try_from(col).ok()?).ok()?;
        let cy = CoordY::try_new(u8::try_from(row).ok()?).ok()?;
        Some(Coord::builder().x(cx).y(cy).build())
    }
}

/// Custom single-element GPUI board renderer reading state directly from [`MinysweeperView`]
pub(crate) struct BoardElement {
    view: Entity<MinysweeperView>,
    interaction: Rc<RefCell<BoardInteractionState>>,
}

impl BoardElement {
    pub(crate) fn new(view: Entity<MinysweeperView>, interaction: Rc<RefCell<BoardInteractionState>>) -> Self {
        Self { view, interaction }
    }
}

impl Element for BoardElement {
    type RequestLayoutState = ();
    type PrepaintState = Option<(Hitbox, GridGeometry)>;

    fn id(&self) -> Option<ElementId> {
        Some(ElementId::Name("minysweeper-board".into()))
    }

    fn source_location(&self) -> Option<&'static panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = relative(1.0).into();
        style.size.height = relative(1.0).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let Screen::Game(board) = &self.view.read(cx).app.screen else {
            return None;
        };
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        let geom = GridGeometry::fit(board.dimensions, bounds);
        Some((hitbox, geom))
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some((hitbox, geom)) = prepaint.clone() else {
            return;
        };

        let (theme, active, pointing) = {
            let view = self.view.read(cx);
            let Screen::Game(board) = &view.app.screen else {
                return;
            };
            let active = board.outcome.is_none();
            if !active {
                self.interaction.borrow_mut().clear();
            }
            let hovered = self.interaction.borrow().hovered;
            let pointing = active
                && hitbox.is_hovered(window)
                && hovered.is_some_and(|coord| !matches!(board.get(coord).revealed_clue(), Some(0)));
            (view.theme, active, pointing)
        };

        window.set_cursor_style(
            if pointing {
                CursorStyle::PointingHand
            } else {
                CursorStyle::Arrow
            },
            &hitbox,
        );

        let tile_palette = TilePalette::from_theme(theme);

        window.paint_drop_shadows(
            geom.frame_bounds,
            Corners::all(px(10.0)),
            &[BoxShadow {
                color: gpui::black().alpha(0.16),
                offset: point(px(0.0), px(2.0)),
                blur_radius: px(10.0),
                spread_radius: px(0.0),
                inset: false,
            }],
        );
        window.paint_quad(quad(
            geom.frame_bounds,
            Corners::all(px(10.0)),
            theme.panel,
            Edges::all(px(1.0)),
            tile_palette.border_color,
            BorderStyle::Solid,
        ));

        self.paint_grid_tiles(window, cx, geom, theme, &tile_palette, active);
        self.register_mouse_listeners(window, hitbox, geom);
    }
}

impl BoardElement {
    fn paint_grid_tiles(
        &self,
        window: &mut Window,
        cx: &mut App,
        geom: GridGeometry,
        theme: AppTheme,
        tile_palette: &TilePalette,
        active: bool,
    ) {
        // Pre-shape the 8 clue digits once per frame with bold weight
        let mut digit_font = window.text_style().font();
        digit_font.weight = FontWeight::BOLD;
        let digit_size = px((geom.tile_size * 0.52).clamp(7.0, 22.0));
        let shaped_digits = shape_clue_digits(window, &digit_font, digit_size, &tile_palette.clue_colors);

        #[cfg(feature = "solver")]
        let prob_font = window.text_style().font();
        #[cfg(feature = "solver")]
        let prob_size = px((geom.tile_size * 0.27).clamp(7.5, 11.5));
        #[cfg(feature = "solver")]
        let mut prob_cache: Vec<Option<(Hsla, gpui::ShapedLine)>> = Vec::new();

        let (width, height, chord_preview_xy, hovered_xy, pressed_left_xy) = {
            let view = self.view.read(cx);
            let Screen::Game(board) = &view.app.screen else {
                return;
            };
            let snap = self.interaction.borrow();
            let hovered = active
                .then_some(snap.hovered)
                .flatten()
                .map(|c| (c.x().into_inner(), c.y().into_inner()));
            let pressed = match snap.pressed {
                Some((coord, MouseButton::Left)) if active => Some((coord.x().into_inner(), coord.y().into_inner())),
                _ => None,
            };
            let chord_anchor = chord_preview_anchor(board, &snap).map(|c| (c.x().into_inner(), c.y().into_inner()));
            (
                board.dimensions.width().into_inner(),
                board.dimensions.height().into_inner(),
                chord_anchor,
                hovered,
                pressed,
            )
        };

        let tile_radius = (geom.tile_size * 0.14).clamp(2.0, 5.0);
        let mut flat_idx = 0usize;

        for y in 0..height {
            for x in 0..width {
                let tile_bounds = geom.tile_bounds(x, y);
                let Some(cell_data) = self.read_cell_data(cx, flat_idx, active) else {
                    return;
                };
                let tile_interaction =
                    resolve_tile_interaction(x, y, cell_data.visual, chord_preview_xy, hovered_xy, pressed_left_xy);

                paint_tile(
                    window,
                    cx,
                    theme,
                    tile_palette,
                    &shaped_digits,
                    digit_size,
                    #[cfg(feature = "pattern")]
                    cell_data.highlight,
                    #[cfg(feature = "solver")]
                    cell_data.prob_value,
                    #[cfg(feature = "solver")]
                    &prob_font,
                    #[cfg(feature = "solver")]
                    prob_size,
                    #[cfg(feature = "solver")]
                    &mut prob_cache,
                    tile_bounds,
                    tile_radius,
                    cell_data.visual,
                    tile_interaction,
                );
                flat_idx += 1;
            }
        }
    }

    #[cfg_attr(
        not(any(feature = "pattern", feature = "solver")),
        allow(
            unused_variables,
            reason = "active is used when pattern or solver overlay is enabled"
        )
    )]
    fn read_cell_data(&self, cx: &App, flat_idx: usize, active: bool) -> Option<CellRenderData> {
        let view = self.view.read(cx);
        let Screen::Game(board) = &view.app.screen else {
            return None;
        };
        let visual = board.cell_at_index(flat_idx);
        Some(CellRenderData {
            visual,
            #[cfg(feature = "pattern")]
            highlight: if active {
                view.app.cached_highlights.get_index(flat_idx)
            } else {
                HighlightKind::None
            },
            #[cfg(feature = "solver")]
            prob_value: if active && view.app.show_probabilities && visual.is_clickable() {
                view.app.cached_probabilities.get_index(flat_idx)
            } else {
                None
            },
        })
    }

    fn register_mouse_listeners(&self, window: &mut Window, hitbox: Hitbox, geom: GridGeometry) {
        // Pointer hover tracking
        let move_interaction = Rc::clone(&self.interaction);
        let move_hitbox = hitbox.clone();
        let move_view = self.view.clone();
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble {
                return;
            }
            let active = matches!(&move_view.read(cx).app.screen, Screen::Game(b) if b.outcome.is_none());
            let next_hover = if active && move_hitbox.is_hovered(window) {
                geom.coord_at(event.position)
            } else {
                None
            };
            let mut state = move_interaction.borrow_mut();
            if state.hovered != next_hover {
                state.hovered = next_hover;
                drop(state);
                cx.notify(move_view.entity_id());
            }
        });

        // Mouse down (right-click marks immediately; left/middle start press + chord preview)
        let down_interaction = Rc::clone(&self.interaction);
        let down_hitbox = hitbox.clone();
        let down_view = self.view.clone();
        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble || !down_hitbox.is_hovered(window) {
                return;
            }
            let Some(coord) = geom.coord_at(event.position) else {
                return;
            };
            let cell = match &down_view.read(cx).app.screen {
                Screen::Game(board) if board.outcome.is_none() => board.get(coord),
                _ => return,
            };
            match event.button {
                MouseButton::Right => {
                    if cell.is_markable() {
                        down_view.update(cx, |this, cx| this.dispatch(Message::CycleMark(coord), cx));
                    }
                }
                MouseButton::Left | MouseButton::Middle => {
                    let mut state = down_interaction.borrow_mut();
                    state.hovered = Some(coord);
                    state.pressed = Some((coord, event.button));
                    drop(state);
                    cx.notify(down_view.entity_id());
                }
                MouseButton::Navigate(_) => {}
            }
        });

        // Mouse up (commits reveal, chord, or flag-chord when released on the same tile)
        let up_interaction = Rc::clone(&self.interaction);
        let up_hitbox = hitbox;
        let up_view = self.view.clone();
        window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble {
                return;
            }
            let mut state = up_interaction.borrow_mut();
            let Some((pressed_coord, pressed_button)) = state.pressed else {
                return;
            };
            if pressed_button != event.button {
                return;
            }
            state.pressed = None;
            drop(state);
            cx.notify(up_view.entity_id());

            if !up_hitbox.is_hovered(window) {
                return;
            }
            let Some(released_coord) = geom.coord_at(event.position) else {
                return;
            };
            if released_coord != pressed_coord {
                return;
            }

            let cell = match &up_view.read(cx).app.screen {
                Screen::Game(board) if board.outcome.is_none() => board.get(released_coord),
                _ => return,
            };
            let message = if event.button == MouseButton::Left && cell.is_clickable() {
                Some(Message::Reveal(released_coord))
            } else if event.button == MouseButton::Left && matches!(cell.revealed_clue(), Some(1..=8)) {
                Some(Message::ChordTile(released_coord))
            } else if event.button == MouseButton::Middle && matches!(cell.revealed_clue(), Some(1..=8)) {
                Some(Message::FlagChordTile(released_coord))
            } else {
                None
            };

            if let Some(msg) = message {
                up_view.update(cx, |this, cx| this.dispatch(msg, cx));
            }
        });
    }
}

#[derive(Clone, Copy)]
struct CellRenderData {
    visual: TileVisual,
    #[cfg(feature = "pattern")]
    highlight: HighlightKind,
    #[cfg(feature = "solver")]
    prob_value: Option<minysweeper_lib::solver::CellProbability>,
}

fn resolve_tile_interaction(
    x: u8,
    y: u8,
    visual: TileVisual,
    chord_preview_xy: Option<(u8, u8)>,
    hovered_xy: Option<(u8, u8)>,
    pressed_left_xy: Option<(u8, u8)>,
) -> TileInteraction {
    if chord_preview_xy == Some((x, y)) {
        TileInteraction::ChordAnchor
    } else if chord_preview_xy.is_some_and(|(cx_coord, cy_coord)| {
        visual.is_clickable() && cx_coord.abs_diff(x) <= 1 && cy_coord.abs_diff(y) <= 1
    }) {
        TileInteraction::ChordNeighbor
    } else if hovered_xy == Some((x, y)) {
        if pressed_left_xy == Some((x, y)) {
            TileInteraction::Pressed
        } else {
            TileInteraction::Hovered
        }
    } else {
        TileInteraction::Idle
    }
}

fn chord_preview_anchor(board: &BoardView, state: &BoardInteractionState) -> Option<Coord> {
    if board.outcome.is_some() {
        return None;
    }
    let (pressed_coord, button) = state.pressed?;
    if state.hovered != Some(pressed_coord) || !matches!(button, MouseButton::Left | MouseButton::Middle) {
        return None;
    }
    matches!(board.get(pressed_coord).revealed_clue(), Some(1..=8)).then_some(pressed_coord)
}

#[allow(clippy::too_many_arguments, reason = "single-tile GPU rendering helper")]
fn paint_tile(
    window: &mut Window,
    cx: &mut App,
    theme: AppTheme,
    tile_palette: &TilePalette,
    shaped_digits: &[gpui::ShapedLine; 8],
    digit_size: Pixels,
    #[cfg(feature = "pattern")] highlight: HighlightKind,
    #[cfg(feature = "solver")] prob_value: Option<minysweeper_lib::solver::CellProbability>,
    #[cfg(feature = "solver")] prob_font: &Font,
    #[cfg(feature = "solver")] prob_size: Pixels,
    #[cfg(feature = "solver")] prob_cache: &mut Vec<Option<(Hsla, gpui::ShapedLine)>>,
    tile_bounds: Bounds<Pixels>,
    tile_radius: f32,
    visual: TileVisual,
    interaction: TileInteraction,
) {
    #[cfg_attr(not(feature = "solver"), allow(unused_mut, reason = "mutated by solver overlay"))]
    let (mut bg, mut border_color, mut border_width, mut mark) = tile_appearance(tile_palette, visual, interaction);

    if interaction == TileInteraction::ChordAnchor {
        border_color = theme.primary;
        border_width = 1.5;
    }

    #[cfg(feature = "solver")]
    if let Some(prob) = prob_value {
        bg = theme.probability_tile_color(bg, prob.value(), interaction == TileInteraction::Hovered);
        if prob.is_certain_safe() {
            border_color = theme.strong_tint(theme.success);
            border_width = 1.5;
        } else if prob.is_certain_mine() {
            border_color = theme.strong_tint(theme.danger);
            border_width = 1.5;
        }
        if visual == TileVisual::Question {
            mark = Some(TileMark::Question(readable_hsla(bg, theme.primary)));
        }
    }

    #[cfg(feature = "pattern")]
    apply_pattern_highlight(highlight, theme, &mut bg, &mut border_color, &mut border_width);

    window.paint_quad(quad(
        tile_bounds,
        Corners::all(px(tile_radius)),
        bg,
        Edges::all(px(border_width)),
        border_color,
        BorderStyle::Solid,
    ));

    match mark {
        Some(TileMark::Number(digit_idx)) => {
            paint_centered_line(window, cx, tile_bounds, &shaped_digits[digit_idx], digit_size);
        }
        Some(TileMark::Flag { flag, pole }) => draw_flag(window, cx, tile_bounds, flag, pole),
        Some(TileMark::Question(color)) => draw_question(window, cx, tile_bounds, color),
        Some(TileMark::Mine { body, glint }) => draw_mine(window, cx, tile_bounds, body, glint, false),
        Some(TileMark::ExplodedMine { body, glint }) => draw_mine(window, cx, tile_bounds, body, glint, true),
        Some(TileMark::WrongFlag { flag, pole, cross }) => {
            draw_wrong_flag(window, cx, tile_bounds, flag, pole, cross);
        }
        None => {}
    }

    #[cfg(feature = "solver")]
    if let Some(prob) = prob_value
        && visual == TileVisual::Unrevealed
        && f32::from(tile_bounds.size.width) >= 22.0
    {
        let fg = theme.text_on(bg);
        let pct_clamped = usize::from(probability_display_percent(prob));
        let cache_idx = pct_clamped + if prob.is_exact() { 0 } else { 101 };
        if prob_cache.is_empty() {
            prob_cache.resize_with(202, || None);
        }
        let entry = &mut prob_cache[cache_idx];
        let needs_shape = !matches!(entry, Some((cached_fg, _)) if *cached_fg == fg);
        if needs_shape {
            let formatted = format_probability(prob);
            let run = TextRun {
                len: formatted.len(),
                font: prob_font.clone(),
                color: fg,
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let shaped = window
                .text_system()
                .shape_line(SharedString::from(formatted), prob_size, &[run], None);
            *entry = Some((fg, shaped));
        }
        if let Some((_, shaped)) = entry.as_ref() {
            paint_centered_line(window, cx, tile_bounds, shaped, prob_size);
        }
    }
}

fn shape_clue_digits(window: &Window, font: &Font, font_size: Pixels, colors: &[Hsla; 8]) -> [gpui::ShapedLine; 8] {
    const DIGITS: [&str; 8] = ["1", "2", "3", "4", "5", "6", "7", "8"];
    std::array::from_fn(|index| {
        let run = TextRun {
            len: 1,
            font: font.clone(),
            color: colors[index],
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        window
            .text_system()
            .shape_line(SharedString::new_static(DIGITS[index]), font_size, &[run], None)
    })
}

fn paint_centered_line(
    window: &mut Window,
    cx: &mut App,
    bounds: Bounds<Pixels>,
    shaped: &gpui::ShapedLine,
    line_height: Pixels,
) {
    let origin = point(
        bounds.origin.x + (bounds.size.width - shaped.width) * 0.5,
        bounds.origin.y + (bounds.size.height - line_height) * 0.5,
    );
    let _ = shaped.paint(origin, line_height, TextAlign::Left, None, window, cx);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TileInteraction {
    Idle,
    Hovered,
    Pressed,
    ChordAnchor,
    ChordNeighbor,
}

#[derive(Clone, Copy)]
enum TileMark {
    Number(usize),
    Flag { flag: Hsla, pole: Hsla },
    Question(Hsla),
    Mine { body: Hsla, glint: Hsla },
    ExplodedMine { body: Hsla, glint: Hsla },
    WrongFlag { flag: Hsla, pole: Hsla, cross: Hsla },
}

struct TilePalette {
    revealed_bg: Hsla,
    revealed_border_color: Hsla,
    border_color: Hsla,
    interactive_bgs: [Hsla; 4],
    clue_colors: [Hsla; 8],
    flag_colors: [(Hsla, Hsla); 4],
    question_colors: [Hsla; 4],
    exploded_bg: Hsla,
    exploded_body: Hsla,
    mine_bg: Hsla,
    mine_body: Hsla,
    wrong_flag_bg: Hsla,
    wrong_flag_colors: (Hsla, Hsla, Hsla),
    won_flag_bg: Hsla,
    won_flag_colors: (Hsla, Hsla),
}

impl TilePalette {
    fn from_theme(theme: AppTheme) -> Self {
        let interactive_bgs = [
            theme.tile_interactive_color(false, false, false),
            theme.tile_interactive_color(true, false, false),
            theme.tile_interactive_color(false, true, false),
            theme.tile_interactive_color(false, false, true),
        ];
        let flag_colors = interactive_bgs.map(|bg| (readable_hsla(bg, theme.danger), theme.text_on(bg)));
        let question_colors = interactive_bgs.map(|bg| readable_hsla(bg, theme.primary));
        let clue_colors = [
            theme.clue_number_color(1),
            theme.clue_number_color(2),
            theme.clue_number_color(3),
            theme.clue_number_color(4),
            theme.clue_number_color(5),
            theme.clue_number_color(6),
            theme.clue_number_color(7),
            theme.clue_number_color(8),
        ];

        let danger_weak = theme.soft_tint(theme.danger);
        let success_weak = theme.soft_tint(theme.success);
        let exploded_bg = theme.danger;
        let exploded_body = theme.text_on(exploded_bg);
        let mine_bg = mix_hsla(theme.surface, danger_weak, 0.45);
        let mine_body = theme.text_on(mine_bg);
        let wrong_flag_bg = danger_weak;
        let wrong_flag_text = theme.text_on(wrong_flag_bg);
        let wrong_flag_colors = (
            readable_hsla(wrong_flag_bg, theme.danger),
            wrong_flag_text,
            wrong_flag_text,
        );
        let won_flag_bg = success_weak;
        let won_flag_colors = (readable_hsla(won_flag_bg, theme.success), theme.text_on(won_flag_bg));

        Self {
            revealed_bg: theme.surface,
            revealed_border_color: theme.tile_revealed_border_color(),
            border_color: theme.border,
            interactive_bgs,
            clue_colors,
            flag_colors,
            question_colors,
            exploded_bg,
            exploded_body,
            mine_bg,
            mine_body,
            wrong_flag_bg,
            wrong_flag_colors,
            won_flag_bg,
            won_flag_colors,
        }
    }
}

const fn interactive_variant_index(interaction: TileInteraction) -> usize {
    match interaction {
        TileInteraction::Idle | TileInteraction::ChordAnchor => 0,
        TileInteraction::Hovered => 1,
        TileInteraction::Pressed => 2,
        TileInteraction::ChordNeighbor => 3,
    }
}

fn tile_appearance(
    tile_palette: &TilePalette,
    visual: TileVisual,
    interaction: TileInteraction,
) -> (Hsla, Hsla, f32, Option<TileMark>) {
    let variant_idx = interactive_variant_index(interaction);
    let interactive_bg = tile_palette.interactive_bgs[variant_idx];

    let (bg, mark) = match visual {
        TileVisual::Revealed0 => (tile_palette.revealed_bg, None),
        TileVisual::Revealed1
        | TileVisual::Revealed2
        | TileVisual::Revealed3
        | TileVisual::Revealed4
        | TileVisual::Revealed5
        | TileVisual::Revealed6
        | TileVisual::Revealed7
        | TileVisual::Revealed8 => {
            let idx = usize::from((visual as u8) - 1);
            (tile_palette.revealed_bg, Some(TileMark::Number(idx)))
        }
        TileVisual::Unrevealed => (interactive_bg, None),
        TileVisual::Flagged => {
            let (flag, pole) = tile_palette.flag_colors[variant_idx];
            (interactive_bg, Some(TileMark::Flag { flag, pole }))
        }
        TileVisual::Question => (
            interactive_bg,
            Some(TileMark::Question(tile_palette.question_colors[variant_idx])),
        ),
        TileVisual::ExplodedMine => (
            tile_palette.exploded_bg,
            Some(TileMark::ExplodedMine {
                body: tile_palette.exploded_body,
                glint: tile_palette.exploded_bg,
            }),
        ),
        TileVisual::Mine => (
            tile_palette.mine_bg,
            Some(TileMark::Mine {
                body: tile_palette.mine_body,
                glint: tile_palette.mine_bg,
            }),
        ),
        TileVisual::WrongFlag => {
            let (flag, pole, cross) = tile_palette.wrong_flag_colors;
            (
                tile_palette.wrong_flag_bg,
                Some(TileMark::WrongFlag { flag, pole, cross }),
            )
        }
        TileVisual::WonFlag => {
            let (flag, pole) = tile_palette.won_flag_colors;
            (tile_palette.won_flag_bg, Some(TileMark::Flag { flag, pole }))
        }
    };

    let border_color = if visual.is_revealed() {
        tile_palette.revealed_border_color
    } else {
        tile_palette.border_color
    };

    (bg, border_color, 1.0, mark)
}

#[cfg(feature = "pattern")]
fn apply_pattern_highlight(
    kind: HighlightKind,
    theme: AppTheme,
    bg: &mut Hsla,
    border_color: &mut Hsla,
    border_width: &mut f32,
) {
    if kind == HighlightKind::None {
        return;
    }
    let accent = theme.highlight_accent(kind);
    *bg = mix_hsla(*bg, accent, if kind == HighlightKind::Matched { 0.16 } else { 0.28 });
    *border_color = accent;
    *border_width = if kind == HighlightKind::Matched { 1.5 } else { 2.0 };
}
