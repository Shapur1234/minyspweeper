//! Zero-copy GPU-accelerated [`BoardElement`] rendering up to `50 × 50` tiles in one draw pass

use std::{cell::RefCell, panic, rc::Rc};

use gpui::{
    App, BorderStyle, Bounds, BoxShadow, ContentMask, Corners, CursorStyle, DispatchPhase, Edges, Element, ElementId,
    Entity, Font, FontWeight, GlobalElementId, Hitbox, HitboxBehavior, Hsla, InspectorElementId, LayoutId, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, SharedString, Style, TextAlign, TextRun, Window,
    point, px, quad, relative, size,
};
use minysweeper_lib::board::{Coord, CoordX, CoordY, Dimensions};

#[cfg(feature = "solver")]
use crate::app::{format_probability, probability_display_percent};
#[cfg(feature = "pattern")]
use crate::patterns::HighlightKind;
use crate::{
    app::{Message, Screen, TapMode},
    engine::{BoardView, TileVisual},
    theme::{AppTheme, mix_hsla, readable_hsla},
    view::{
        MinysweeperView,
        icons::{draw_flag, draw_mine, draw_question, draw_wrong_flag},
    },
};

const MIN_TILE_SIZE: f32 = 6.0;
const MAX_TILE_SIZE: f32 = 40.0;
const MAX_ZOOMED_TILE_SIZE: f32 = 48.0;
const MIN_ZOOM: f32 = 1.0;
const MAX_ZOOM: f32 = 4.0;
const ZOOM_STEP: f32 = 1.4;
const PAN_DRAG_THRESHOLD_PX: f32 = 8.0;
const FRAME_PADDING_DEFAULT: f32 = 10.0;
const FRAME_PADDING_COMPACT: f32 = 5.0;

/// Persistent pointer, zoom, and pan interaction state for the Minesweeper board across frames
#[derive(Debug)]
pub(crate) struct BoardInteractionState {
    pub(crate) hovered: Option<Coord>,
    pub(crate) pressed: Option<(Coord, MouseButton)>,
    pub(crate) zoom: f32,
    pub(crate) pan_x: f32,
    pub(crate) pan_y: f32,
    pub(crate) drag_origin: Option<Point<Pixels>>,
    pub(crate) pan_start: (f32, f32),
    pub(crate) is_panning: bool,
}

impl Default for BoardInteractionState {
    fn default() -> Self {
        Self {
            hovered: None,
            pressed: None,
            zoom: MIN_ZOOM,
            pan_x: 0.0,
            pan_y: 0.0,
            drag_origin: None,
            pan_start: (0.0, 0.0),
            is_panning: false,
        }
    }
}

impl BoardInteractionState {
    pub(crate) fn clear(&mut self) {
        self.clear_pointer();
        self.reset_zoom();
    }

    pub(crate) fn clear_pointer(&mut self) {
        self.hovered = None;
        self.pressed = None;
        self.drag_origin = None;
        self.is_panning = false;
    }

    pub(crate) fn zoom_in(&mut self) {
        self.zoom = (self.zoom * ZOOM_STEP).min(MAX_ZOOM);
    }

    pub(crate) fn zoom_out(&mut self) {
        let next = self.zoom / ZOOM_STEP;
        if next <= 1.05 {
            self.reset_zoom();
        } else {
            self.zoom = next;
        }
    }

    pub(crate) fn reset_zoom(&mut self) {
        self.zoom = MIN_ZOOM;
        self.pan_x = 0.0;
        self.pan_y = 0.0;
        self.drag_origin = None;
        self.is_panning = false;
    }

    pub(crate) fn is_zoomed(&self) -> bool {
        self.zoom > 1.01
    }

    pub(crate) fn can_zoom_in(&self) -> bool {
        self.zoom < MAX_ZOOM - 0.01
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct GridGeometry {
    dimensions: Dimensions,
    tile_size: f32,
    gap: f32,
    origin_x: f32,
    origin_y: f32,
    max_pan_x: f32,
    max_pan_y: f32,
    frame_bounds: Bounds<Pixels>,
}

impl GridGeometry {
    fn fit(dimensions: Dimensions, bounds: Bounds<Pixels>, frame_padding: f32, zoom: f32, pan: (f32, f32)) -> Self {
        let cols = f32::from(dimensions.width().into_inner());
        let rows = f32::from(dimensions.height().into_inner());
        let bounds_w = f32::from(bounds.size.width);
        let bounds_h = f32::from(bounds.size.height);
        let usable_w = (bounds_w - frame_padding * 2.0).max(1.0);
        let usable_h = (bounds_h - frame_padding * 2.0).max(1.0);
        let approx_tile = (usable_w / cols).min(usable_h / rows);
        let gap = if approx_tile * zoom >= 18.0 { 2.0 } else { 1.0 };

        let fit_tile = (((usable_w - gap * (cols - 1.0)) / cols).min((usable_h - gap * (rows - 1.0)) / rows))
            .clamp(MIN_TILE_SIZE, MAX_TILE_SIZE);
        let zoomed_tile = if zoom > 1.01 {
            (fit_tile * zoom).clamp(MIN_TILE_SIZE, MAX_ZOOMED_TILE_SIZE)
        } else {
            fit_tile
        };
        // Snap tile size to whole pixels when comfortable so gaps and borders remain uniform
        let tile_size = if zoomed_tile >= 10.0 {
            zoomed_tile.floor()
        } else {
            zoomed_tile
        };

        let grid_w = cols * tile_size + gap * (cols - 1.0);
        let grid_h = rows * tile_size + gap * (rows - 1.0);
        let frame_w = grid_w + frame_padding * 2.0;
        let frame_h = grid_h + frame_padding * 2.0;
        let max_pan_x = ((frame_w - bounds_w) * 0.5).max(0.0);
        let max_pan_y = ((frame_h - bounds_h) * 0.5).max(0.0);
        let clamped_pan_x = pan.0.clamp(-max_pan_x, max_pan_x);
        let clamped_pan_y = pan.1.clamp(-max_pan_y, max_pan_y);
        let frame_x = (f32::from(bounds.origin.x) + (bounds_w - frame_w) * 0.5 + clamped_pan_x).round();
        let frame_y = (f32::from(bounds.origin.y) + (bounds_h - frame_h) * 0.5 + clamped_pan_y).round();

        Self {
            dimensions,
            tile_size,
            gap,
            origin_x: frame_x + frame_padding,
            origin_y: frame_y + frame_padding,
            max_pan_x,
            max_pan_y,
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
    compact: bool,
}

impl BoardElement {
    pub(crate) fn new(
        view: Entity<MinysweeperView>,
        interaction: Rc<RefCell<BoardInteractionState>>,
        compact: bool,
    ) -> Self {
        Self {
            view,
            interaction,
            compact,
        }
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
        let frame_padding = if self.compact {
            FRAME_PADDING_COMPACT
        } else {
            FRAME_PADDING_DEFAULT
        };
        let mut interaction = self.interaction.borrow_mut();
        let geom = GridGeometry::fit(
            board.dimensions,
            bounds,
            frame_padding,
            interaction.zoom,
            (interaction.pan_x, interaction.pan_y),
        );
        interaction.pan_x = interaction.pan_x.clamp(-geom.max_pan_x, geom.max_pan_x);
        interaction.pan_y = interaction.pan_y.clamp(-geom.max_pan_y, geom.max_pan_y);
        drop(interaction);
        Some((hitbox, geom))
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some((hitbox, geom)) = prepaint.clone() else {
            return;
        };

        let (theme, active, pointing, is_panning) = {
            let view = self.view.read(cx);
            let Screen::Game(board) = &view.app.screen else {
                return;
            };
            let active = board.outcome.is_none();
            if !active {
                self.interaction.borrow_mut().clear_pointer();
            }
            let snap = self.interaction.borrow();
            let hovered = snap.hovered;
            let is_panning = snap.is_panning;
            let pointing = active
                && hitbox.is_hovered(window)
                && hovered.is_some_and(|coord| !matches!(board.get(coord).revealed_clue(), Some(0)));
            (view.theme, active, pointing, is_panning)
        };

        window.set_cursor_style(
            if is_panning {
                CursorStyle::ClosedHand
            } else if pointing {
                CursorStyle::PointingHand
            } else {
                CursorStyle::Arrow
            },
            &hitbox,
        );

        let tile_palette = TilePalette::from_theme(theme);

        window.with_content_mask(Some(ContentMask { bounds }), |window| {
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
        });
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
        self.register_mouse_move(window, hitbox.clone(), geom);
        self.register_mouse_down(window, hitbox.clone(), geom);
        self.register_mouse_up(window, hitbox, geom);
    }

    fn register_mouse_move(&self, window: &mut Window, hitbox: Hitbox, geom: GridGeometry) {
        let interaction = Rc::clone(&self.interaction);
        let view = self.view.clone();
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble {
                return;
            }
            let mut state = interaction.borrow_mut();
            if event.pressed_button == Some(MouseButton::Left)
                && (geom.max_pan_x > 0.5 || geom.max_pan_y > 0.5)
                && let Some(origin) = state.drag_origin
            {
                let dx = f32::from(event.position.x - origin.x);
                let dy = f32::from(event.position.y - origin.y);
                if !state.is_panning && dx.hypot(dy) >= PAN_DRAG_THRESHOLD_PX {
                    state.is_panning = true;
                    state.pressed = None;
                    state.hovered = None;
                }
                if state.is_panning {
                    state.pan_x = (state.pan_start.0 + dx).clamp(-geom.max_pan_x, geom.max_pan_x);
                    state.pan_y = (state.pan_start.1 + dy).clamp(-geom.max_pan_y, geom.max_pan_y);
                    drop(state);
                    cx.notify(view.entity_id());
                    return;
                }
            }
            let active = matches!(&view.read(cx).app.screen, Screen::Game(b) if b.outcome.is_none());
            let next_hover = if active && hitbox.is_hovered(window) {
                geom.coord_at(event.position)
            } else {
                None
            };
            if state.hovered != next_hover {
                state.hovered = next_hover;
                drop(state);
                cx.notify(view.entity_id());
            }
        });
    }

    fn register_mouse_down(&self, window: &mut Window, hitbox: Hitbox, geom: GridGeometry) {
        let interaction = Rc::clone(&self.interaction);
        let view = self.view.clone();
        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble || !hitbox.is_hovered(window) {
                return;
            }
            if event.button == MouseButton::Left && (geom.max_pan_x > 0.5 || geom.max_pan_y > 0.5) {
                let mut state = interaction.borrow_mut();
                state.drag_origin = Some(event.position);
                state.pan_start = (state.pan_x, state.pan_y);
                state.is_panning = false;
                drop(state);
            }
            let Some(coord) = geom.coord_at(event.position) else {
                return;
            };
            let cell = match &view.read(cx).app.screen {
                Screen::Game(board) if board.outcome.is_none() => board.get(coord),
                _ => return,
            };
            match event.button {
                MouseButton::Right => {
                    if cell.is_markable() {
                        view.update(cx, |this, cx| this.dispatch(Message::CycleMark(coord), cx));
                    }
                }
                MouseButton::Left | MouseButton::Middle => {
                    let mut state = interaction.borrow_mut();
                    state.hovered = Some(coord);
                    state.pressed = Some((coord, event.button));
                    drop(state);
                    cx.notify(view.entity_id());
                }
                MouseButton::Navigate(_) => {}
            }
        });
    }

    fn register_mouse_up(&self, window: &mut Window, hitbox: Hitbox, geom: GridGeometry) {
        let interaction = Rc::clone(&self.interaction);
        let view = self.view.clone();
        window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble {
                return;
            }
            let mut state = interaction.borrow_mut();
            if event.button == MouseButton::Left && state.is_panning {
                state.is_panning = false;
                state.drag_origin = None;
                state.pressed = None;
                drop(state);
                cx.notify(view.entity_id());
                return;
            }
            if event.button == MouseButton::Left {
                state.drag_origin = None;
            }
            let Some((pressed_coord, pressed_button)) = state.pressed else {
                return;
            };
            if pressed_button != event.button {
                return;
            }
            state.pressed = None;
            drop(state);
            cx.notify(view.entity_id());

            if !hitbox.is_hovered(window) {
                return;
            }
            let Some(released_coord) = geom.coord_at(event.position) else {
                return;
            };
            if released_coord != pressed_coord {
                return;
            }

            let (cell, tap_mode) = {
                let view_ref = view.read(cx);
                let Screen::Game(board) = &view_ref.app.screen else {
                    return;
                };
                if board.outcome.is_some() {
                    return;
                }
                (board.get(released_coord), view_ref.app.tap_mode)
            };
            if let Some(msg) = resolve_click_message(event.button, tap_mode, cell, released_coord) {
                view.update(cx, |this, cx| this.dispatch(msg, cx));
            }
        });
    }
}

fn resolve_click_message(button: MouseButton, tap_mode: TapMode, cell: TileVisual, coord: Coord) -> Option<Message> {
    match (button, tap_mode) {
        (MouseButton::Left, TapMode::Reveal) if cell.is_clickable() => Some(Message::Reveal(coord)),
        (MouseButton::Left, TapMode::Reveal) if matches!(cell.revealed_clue(), Some(1..=8)) => {
            Some(Message::ChordTile(coord))
        }
        (MouseButton::Left, TapMode::Flag) if cell.is_markable() => Some(Message::CycleMark(coord)),
        (MouseButton::Left, TapMode::Flag) | (MouseButton::Middle, _)
            if matches!(cell.revealed_clue(), Some(1..=8)) =>
        {
            Some(Message::FlagChordTile(coord))
        }
        _ => None,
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

#[cfg(test)]
mod tests {
    use minysweeper_lib::board::{BoardHeight, BoardWidth};

    use super::*;

    fn test_dims(width: u8, height: u8) -> Dimensions {
        Dimensions::builder()
            .width(BoardWidth::try_new(width).unwrap())
            .height(BoardHeight::try_new(height).unwrap())
            .build()
    }

    fn test_coord(x: u8, y: u8) -> Coord {
        Coord::builder()
            .x(CoordX::try_new(x).unwrap())
            .y(CoordY::try_new(y).unwrap())
            .build()
    }

    #[test]
    fn test_grid_geometry_zoom_and_pan_clamping() {
        let bounds = Bounds::new(point(px(0.0), px(0.0)), size(px(360.0), px(500.0)));
        let dims = test_dims(30, 16);

        let fit = GridGeometry::fit(dims, bounds, FRAME_PADDING_COMPACT, 1.0, (0.0, 0.0));
        assert!(fit.tile_size < 14.0);
        assert_eq!(fit.max_pan_x, 0.0);

        let zoomed = GridGeometry::fit(dims, bounds, FRAME_PADDING_COMPACT, 2.5, (5000.0, -5000.0));
        assert!(zoomed.tile_size > fit.tile_size);
        assert!(zoomed.max_pan_x > 0.0);

        // Verify tile hit-testing matches tile_bounds center even when zoomed and panned
        let center_tile = zoomed.tile_bounds(15, 8);
        let center_point = point(
            center_tile.origin.x + center_tile.size.width * 0.5,
            center_tile.origin.y + center_tile.size.height * 0.5,
        );
        assert_eq!(zoomed.coord_at(center_point), Some(test_coord(15, 8)));
    }

    #[test]
    fn test_board_interaction_zoom_lifecycle() {
        let mut state = BoardInteractionState::default();
        assert!(!state.is_zoomed());
        assert!(state.can_zoom_in());

        state.zoom_in();
        assert!(state.is_zoomed());

        for _ in 0..10 {
            state.zoom_in();
        }
        assert!(!state.can_zoom_in());

        state.pan_x = 42.0;
        state.reset_zoom();
        assert!(!state.is_zoomed());
        assert_eq!(state.pan_x, 0.0);
        assert_eq!(state.pan_y, 0.0);
    }

    #[test]
    fn test_resolve_click_message_respects_tap_mode() {
        let coord = test_coord(2, 3);
        assert!(matches!(
            resolve_click_message(MouseButton::Left, TapMode::Reveal, TileVisual::Unrevealed, coord),
            Some(Message::Reveal(c)) if c == coord
        ));
        assert!(matches!(
            resolve_click_message(MouseButton::Left, TapMode::Flag, TileVisual::Unrevealed, coord),
            Some(Message::CycleMark(c)) if c == coord
        ));
        assert!(matches!(
            resolve_click_message(MouseButton::Left, TapMode::Flag, TileVisual::Flagged, coord),
            Some(Message::CycleMark(c)) if c == coord
        ));
        assert!(matches!(
            resolve_click_message(MouseButton::Left, TapMode::Reveal, TileVisual::Revealed2, coord),
            Some(Message::ChordTile(c)) if c == coord
        ));
        assert!(matches!(
            resolve_click_message(MouseButton::Left, TapMode::Flag, TileVisual::Revealed2, coord),
            Some(Message::FlagChordTile(c)) if c == coord
        ));
        assert!(matches!(
            resolve_click_message(MouseButton::Middle, TapMode::Reveal, TileVisual::Revealed2, coord),
            Some(Message::FlagChordTile(c)) if c == coord
        ));
    }
}
