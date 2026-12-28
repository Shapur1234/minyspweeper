//! Root GPUI application view, status header, async engine event bridge, and action bindings

mod board;
mod controls;
mod icons;
mod menu;
#[cfg(feature = "pattern")]
mod sidebar;

use std::{cell::RefCell, rc::Rc};

use gpui::{
    AnyElement, App, Context, FocusHandle, FontWeight, IntoElement, KeyBinding, Render, Subscription, Task, Window,
    actions, div, prelude::*, px,
};
use minysweeper_lib::board::GameStatus;

#[cfg(feature = "solver")]
use crate::app::format_probability;
#[cfg(feature = "solver")]
use crate::view::controls::checkbox_control;
use crate::{
    app::{Message, Minysweeper, Screen, Shortcut, TapMode},
    engine::{GameOutcome, spawn_engine_on},
    theme::AppTheme,
    view::{
        board::{BoardElement, BoardInteractionState},
        controls::{BadgeVariant, ButtonVariant, ButtonWidth, action_button_with_icon, badge_pill, header_surface},
        icons::{InlineIcon, inline_icon, loading_spinner},
    },
};

/// Bundled font family name registered on WebAssembly builds
#[cfg(target_arch = "wasm32")]
pub(crate) const WASM_FONT_FAMILY: &str = "Liberation Sans";

const COMPACT_MAX_WIDTH: f32 = 640.0;
const MEDIUM_MAX_WIDTH: f32 = 960.0;

/// Responsive viewport breakpoint derived from the current window width
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ViewportLayout {
    /// Narrow phone screens (`width < 640px`)
    Compact,
    /// Landscape phones, small tablets, and narrow windows (`640px <= width < 960px`)
    Medium,
    /// Full desktop viewports (`width >= 960px`)
    Expanded,
}

impl ViewportLayout {
    pub(crate) fn from_width(width: f32) -> Self {
        if width < COMPACT_MAX_WIDTH {
            Self::Compact
        } else if width < MEDIUM_MAX_WIDTH {
            Self::Medium
        } else {
            Self::Expanded
        }
    }

    pub(crate) const fn is_compact(self) -> bool {
        matches!(self, Self::Compact)
    }

    /// Whether the pattern rules panel replaces the board as a full-width sheet
    #[cfg(feature = "pattern")]
    pub(crate) const fn uses_rules_sheet(self) -> bool {
        matches!(self, Self::Compact)
    }
}

actions!(minysweeper, [Confirm, Back, Restart, ToggleTapMode]);
#[cfg(feature = "solver")]
actions!(minysweeper, [ToggleProbabilities]);
#[cfg(feature = "pattern")]
actions!(minysweeper, [ToggleSidebar]);

/// Registers global keyboard bindings for [`MinysweeperView`] actions
pub(crate) fn bind_shortcuts(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("enter", Confirm, None),
        KeyBinding::new("escape", Back, None),
        KeyBinding::new("r", Restart, None),
        KeyBinding::new("f", ToggleTapMode, None),
        #[cfg(feature = "solver")]
        KeyBinding::new("p", ToggleProbabilities, None),
        #[cfg(feature = "pattern")]
        KeyBinding::new("s", ToggleSidebar, None),
    ]);
}

/// Root GPUI view bridging asynchronous engine events, system theme, and user input
pub(crate) struct MinysweeperView {
    pub(crate) app: Minysweeper,
    pub(crate) theme: AppTheme,
    focus_handle: FocusHandle,
    board_interaction: Rc<RefCell<BoardInteractionState>>,
    _appearance_sub: Subscription,
    _worker_task: Task<()>,
    _engine_task: Task<()>,
}

impl MinysweeperView {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (engine, worker_task) = spawn_engine_on(cx.background_executor());
        #[cfg_attr(
            not(feature = "pattern"),
            allow(unused_mut, reason = "mutated when pattern feature is enabled")
        )]
        let mut app = Minysweeper::with_engine(engine);
        #[cfg(feature = "pattern")]
        {
            let initial_layout = ViewportLayout::from_width(f32::from(window.viewport_size().width));
            app.show_patterns = initial_layout == ViewportLayout::Expanded;
        }
        let theme = AppTheme::for_appearance(window.appearance());
        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);

        let rx = app.engine_rx.clone();
        let engine_task = cx.spawn(async move |view, cx| {
            while let Ok(first) = rx.recv().await {
                let mut batch = vec![first];
                while let Ok(Some(next)) = rx.try_recv() {
                    batch.push(next);
                }
                let updated = view.update(cx, |this, cx| {
                    for event in batch {
                        this.app.update(Message::Engine(event));
                    }
                    cx.notify();
                });
                if updated.is_err() {
                    break;
                }
            }
        });

        let weak_view = cx.entity().downgrade();
        let appearance_sub = window.observe_window_appearance(move |window, cx| {
            let next_theme = AppTheme::for_appearance(window.appearance());
            let _ = weak_view.update(cx, |this, cx| {
                if this.theme != next_theme {
                    this.theme = next_theme;
                    cx.notify();
                }
            });
        });

        Self {
            app,
            theme,
            focus_handle,
            board_interaction: Rc::new(RefCell::new(BoardInteractionState::default())),
            _appearance_sub: appearance_sub,
            _worker_task: worker_task,
            _engine_task: engine_task,
        }
    }

    pub(crate) fn dispatch(&mut self, message: Message, cx: &mut Context<Self>) {
        if matches!(message, Message::StartGame | Message::ReturnToMenu) {
            self.board_interaction.borrow_mut().clear();
        }
        self.app.update(message);
        cx.notify();
    }

    fn header_bar(&self, layout: ViewportLayout, cx: &mut Context<Self>) -> AnyElement {
        let compact = layout.is_compact();
        if compact && matches!(self.app.screen, Screen::Game(_)) {
            return header_surface(self.theme)
                .px(px(8.0))
                .py(px(6.0))
                .w_full()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .flex_shrink_0()
                .child(self.header_left(layout))
                .child(self.header_right(layout, cx))
                .into_any_element();
        }

        header_surface(self.theme)
            .px(px(if compact { 10.0 } else { 12.0 }))
            .py(px(if compact { 7.0 } else { 8.0 }))
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(if layout == ViewportLayout::Expanded { 12.0 } else { 8.0 }))
            .flex_shrink_0()
            .child(self.header_left(layout))
            .child(self.header_right(layout, cx))
            .into_any_element()
    }

    fn header_left(&self, layout: ViewportLayout) -> gpui::Div {
        let theme = self.theme;
        let compact = layout.is_compact();
        let mut left_items = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(if compact { 6.0 } else { 12.0 }));

        match &self.app.screen {
            Screen::Menu => {
                left_items = left_items.child(
                    div()
                        .text_size(px(if compact { 19.0 } else { 21.0 }))
                        .font_weight(FontWeight::BOLD)
                        .text_color(theme.text)
                        .child("Minysweeper"),
                );
            }
            Screen::Game(board) => {
                left_items = left_items.child(status_summary(
                    board.status,
                    board.mine_count,
                    board.outcome,
                    compact,
                    theme,
                ));

                #[cfg(feature = "solver")]
                if board.outcome.is_none() && self.app.show_probabilities {
                    if self.app.cached_probabilities.contradiction {
                        let label = if compact { "Conflict" } else { "Contradiction in flags" };
                        left_items = left_items.child(badge_pill(label, BadgeVariant::Danger, theme));
                    } else if let Some(outside) = self.app.cached_probabilities.outside {
                        let label = if compact {
                            format!("Out: {}", format_probability(outside))
                        } else {
                            format!("Outside: {}", format_probability(outside))
                        };
                        left_items = left_items.child(badge_pill(label, BadgeVariant::Neutral, theme));
                    }
                }
            }
        }

        if self.app.is_engine_busy() {
            left_items = left_items.child(loading_spinner(16.0, theme));
        }

        if let Some(notice) = &self.app.notice {
            left_items = left_items.child(badge_pill(notice.clone(), BadgeVariant::Danger, theme));
        }

        left_items
    }

    fn header_right(&self, layout: ViewportLayout, cx: &mut Context<Self>) -> gpui::Div {
        let theme = self.theme;
        let compact = layout.is_compact();
        let (pad_x, pad_y, font_size) = if compact { (8.0, 5.0, 12.0) } else { (12.0, 6.0, 13.0) };
        let mut right_items = div()
            .flex()
            .flex_wrap()
            .items_center()
            .when(compact, |el| el.w_full().justify_between())
            .gap(px(if compact { 6.0 } else { 8.0 }));

        #[cfg(feature = "solver")]
        if !matches!(self.app.screen, Screen::Menu) {
            right_items = right_items.child(checkbox_control(
                "header-probabilities",
                if compact { "Prob" } else { "Probabilities" },
                self.app.show_probabilities,
                Message::ToggleProbabilities(!self.app.show_probabilities),
                theme,
                cx,
            ));
            if self.app.show_probabilities {
                right_items = right_items.child(checkbox_control(
                    "header-auto-solve",
                    if compact { "Auto" } else { "Auto 0%/100%" },
                    self.app.auto_solve_certain,
                    Message::ToggleAutoSolveCertain(!self.app.auto_solve_certain),
                    theme,
                    cx,
                ));
            }
        }

        if let Screen::Game(board) = &self.app.screen {
            if !compact {
                right_items = right_items.child(self.header_tap_mode_button(cx));
            }

            let restart_label = if board.outcome.is_some() {
                if compact { "Again" } else { "Play Again" }
            } else {
                "Restart"
            };
            right_items = right_items
                .child(action_button_with_icon(
                    "header-restart",
                    Some(InlineIcon::Restart),
                    restart_label,
                    ButtonVariant::Primary,
                    pad_x,
                    pad_y,
                    font_size,
                    ButtonWidth::Auto,
                    Some(Message::StartGame),
                    theme,
                    cx,
                ))
                .child(action_button_with_icon(
                    "header-menu",
                    Some(InlineIcon::Menu),
                    "Menu",
                    ButtonVariant::Secondary,
                    pad_x,
                    pad_y,
                    font_size,
                    ButtonWidth::Auto,
                    Some(Message::ReturnToMenu),
                    theme,
                    cx,
                ));

            #[cfg(feature = "pattern")]
            {
                let label = if self.app.show_patterns {
                    if compact { "Board" } else { "Hide Rules" }
                } else {
                    "Rules"
                };
                right_items = right_items.child(action_button_with_icon(
                    "header-rules",
                    Some(InlineIcon::Rules),
                    label,
                    if compact && self.app.show_patterns {
                        ButtonVariant::Primary
                    } else {
                        ButtonVariant::Secondary
                    },
                    pad_x,
                    pad_y,
                    font_size,
                    ButtonWidth::Auto,
                    Some(Message::TogglePatternsSidebar),
                    theme,
                    cx,
                ));
            }
        }

        right_items
    }

    fn header_tap_mode_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let is_flag_mode = self.app.tap_mode == TapMode::Flag;
        action_button_with_icon(
            "header-tap-mode",
            Some(if is_flag_mode {
                InlineIcon::Flag
            } else {
                InlineIcon::Mine
            }),
            if is_flag_mode { "Flag Mode" } else { "Reveal" },
            if is_flag_mode {
                ButtonVariant::Primary
            } else {
                ButtonVariant::Secondary
            },
            10.0,
            6.0,
            12.0,
            ButtonWidth::Auto,
            Some(Message::SetTapMode(self.app.tap_mode.toggled())),
            self.theme,
            cx,
        )
    }

    fn workspace_view(&self, layout: ViewportLayout, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let compact = layout.is_compact();
        let body: AnyElement = match &self.app.screen {
            Screen::Menu => menu::menu_view(&self.app, theme, layout, cx),
            Screen::Game(_) => {
                let board = div().flex_1().size_full().min_w_0().min_h_0().child(BoardElement::new(
                    cx.entity(),
                    Rc::clone(&self.board_interaction),
                    compact,
                ));

                if compact {
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .size_full()
                        .min_w_0()
                        .min_h_0()
                        .gap(px(6.0))
                        .child(board)
                        .child(self.compact_touch_bar(cx))
                        .into_any_element()
                } else {
                    board.into_any_element()
                }
            }
        };

        #[cfg(feature = "pattern")]
        if self.app.show_patterns && matches!(self.app.screen, Screen::Game(_)) {
            if layout.uses_rules_sheet() {
                return div()
                    .flex()
                    .flex_1()
                    .w_full()
                    .min_h_0()
                    .child(sidebar::pattern_sidebar(&self.app, theme, layout, cx))
                    .into_any_element();
            }
            return div()
                .flex()
                .flex_1()
                .w_full()
                .min_h_0()
                .gap(px(if layout == ViewportLayout::Expanded { 12.0 } else { 8.0 }))
                .child(body)
                .child(sidebar::pattern_sidebar(&self.app, theme, layout, cx))
                .into_any_element();
        }

        div().flex().flex_1().w_full().min_h_0().child(body).into_any_element()
    }

    fn compact_touch_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let is_flag = self.app.tap_mode == TapMode::Flag;
        let (is_zoomed, can_zoom_in) = {
            let state = self.board_interaction.borrow();
            (state.is_zoomed(), state.can_zoom_in())
        };

        let mode_group = div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .child(action_button_with_icon(
                "touch-mode-reveal",
                Some(InlineIcon::Mine),
                "Dig",
                if is_flag {
                    ButtonVariant::Secondary
                } else {
                    ButtonVariant::Primary
                },
                12.0,
                8.0,
                13.0,
                ButtonWidth::Auto,
                Some(Message::SetTapMode(TapMode::Reveal)),
                theme,
                cx,
            ))
            .child(action_button_with_icon(
                "touch-mode-flag",
                Some(InlineIcon::Flag),
                "Flag",
                if is_flag {
                    ButtonVariant::Primary
                } else {
                    ButtonVariant::Secondary
                },
                12.0,
                8.0,
                13.0,
                ButtonWidth::Auto,
                Some(Message::SetTapMode(TapMode::Flag)),
                theme,
                cx,
            ));

        let zoom_out = zoom_button(
            "touch-zoom-out",
            "−",
            is_zoomed,
            theme,
            cx.listener(|this, _, _, cx| {
                this.board_interaction.borrow_mut().zoom_out();
                cx.notify();
            }),
        );
        let zoom_fit = zoom_button(
            "touch-zoom-fit",
            "Fit",
            is_zoomed,
            theme,
            cx.listener(|this, _, _, cx| {
                this.board_interaction.borrow_mut().reset_zoom();
                cx.notify();
            }),
        );
        let zoom_in = zoom_button(
            "touch-zoom-in",
            "+",
            can_zoom_in,
            theme,
            cx.listener(|this, _, _, cx| {
                this.board_interaction.borrow_mut().zoom_in();
                cx.notify();
            }),
        );

        let zoom_group = div()
            .flex()
            .items_center()
            .gap(px(4.0))
            .child(zoom_out)
            .child(zoom_fit)
            .child(zoom_in);

        header_surface(theme)
            .px(px(8.0))
            .py(px(6.0))
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .flex_shrink_0()
            .child(mode_group)
            .child(zoom_group)
            .into_any_element()
    }
}

fn zoom_button(
    id: &'static str,
    label: &'static str,
    enabled: bool,
    theme: AppTheme,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let (bg, fg, border) = if enabled {
        (theme.tile, theme.text_on(theme.tile), theme.border)
    } else {
        (theme.recessed, theme.muted, theme.tile)
    };
    let hover_bg = theme.tile_hover;
    let active_bg = theme.border;

    let mut button = div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .min_w(px(34.0))
        .px(px(8.0))
        .py(px(8.0))
        .rounded(px(7.0))
        .border_1()
        .border_color(border)
        .bg(bg)
        .text_color(fg)
        .text_size(px(13.0))
        .font_weight(FontWeight::MEDIUM)
        .flex_shrink_0()
        .child(label);

    if enabled {
        button = button
            .cursor_pointer()
            .hover(move |style| style.bg(hover_bg))
            .active(move |style| style.bg(active_bg))
            .on_click(on_click);
    }

    button.into_any_element()
}

impl Render for MinysweeperView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme;
        let layout = ViewportLayout::from_width(f32::from(window.viewport_size().width));
        let header = self.header_bar(layout, cx);
        let workspace = self.workspace_view(layout, cx);

        let root = div()
            .id("minysweeper-root")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &Confirm, _, cx| {
                this.dispatch(Message::KeyShortcut(Shortcut::Confirm), cx);
            }))
            .on_action(cx.listener(|this, _: &Back, _, cx| {
                this.dispatch(Message::KeyShortcut(Shortcut::Back), cx);
            }))
            .on_action(cx.listener(|this, _: &Restart, _, cx| {
                this.dispatch(Message::KeyShortcut(Shortcut::Restart), cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleTapMode, _, cx| {
                this.dispatch(Message::KeyShortcut(Shortcut::ToggleTapMode), cx);
            }));

        #[cfg(feature = "solver")]
        let root = root.on_action(cx.listener(|this, _: &ToggleProbabilities, _, cx| {
            this.dispatch(Message::KeyShortcut(Shortcut::ToggleProbabilities), cx);
        }));

        #[cfg(feature = "pattern")]
        let root = root.on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| {
            this.dispatch(Message::KeyShortcut(Shortcut::ToggleSidebar), cx);
        }));

        let (root_pad, root_gap) = match layout {
            ViewportLayout::Compact => (6.0, 6.0),
            ViewportLayout::Medium => (10.0, 8.0),
            ViewportLayout::Expanded => (14.0, 12.0),
        };

        let root = root
            .flex()
            .flex_col()
            .size_full()
            .p(px(root_pad))
            .gap(px(root_gap))
            .bg(theme.surface)
            .text_color(theme.text)
            .child(header)
            .child(workspace);

        #[cfg(target_arch = "wasm32")]
        let root = root.font_family(WASM_FONT_FAMILY);

        root
    }
}

fn status_summary(
    status: GameStatus,
    total_mines: u16,
    outcome: Option<GameOutcome>,
    compact: bool,
    theme: AppTheme,
) -> AnyElement {
    let text_px = if compact { 13.0 } else { 15.0 };
    let banner_px = if compact { 12.0 } else { 14.0 };
    match (outcome, status) {
        (Some(GameOutcome::Won), _) | (_, GameStatus::Won) => {
            let bg = theme.soft_tint(theme.success);
            let fg = theme.text_on(bg);
            let label = if compact {
                format!("Victory — {total_mines} mines")
            } else {
                format!("Victory — {total_mines} mines cleared")
            };
            div()
                .bg(bg)
                .text_color(fg)
                .border_1()
                .border_color(theme.success)
                .rounded(px(8.0))
                .px(px(if compact { 8.0 } else { 10.0 }))
                .py(px(4.0))
                .flex()
                .items_center()
                .gap(px(6.0))
                .text_size(px(banner_px))
                .font_weight(FontWeight::MEDIUM)
                .child(inline_icon(InlineIcon::Flag, 15.0, fg, theme))
                .child(label)
                .into_any_element()
        }
        (Some(GameOutcome::Lost { exploded_at }), _) | (_, GameStatus::Lost { exploded_at }) => {
            let bg = theme.soft_tint(theme.danger);
            let fg = theme.text_on(bg);
            let label = if compact {
                format!("Game Over ({exploded_at})")
            } else {
                format!("Game Over — Detonated at {exploded_at}")
            };
            div()
                .bg(bg)
                .text_color(fg)
                .border_1()
                .border_color(theme.danger)
                .rounded(px(8.0))
                .px(px(if compact { 8.0 } else { 10.0 }))
                .py(px(4.0))
                .flex()
                .items_center()
                .gap(px(6.0))
                .text_size(px(banner_px))
                .font_weight(FontWeight::MEDIUM)
                .child(inline_icon(InlineIcon::Mine, 15.0, fg, theme))
                .child(label)
                .into_any_element()
        }
        (
            None,
            GameStatus::Playing {
                remaining_safe_tiles,
                flags_placed,
            },
        ) => {
            let mines_left = i32::from(total_mines) - i32::from(flags_placed);
            let mines_text = if compact {
                format!("{mines_left}")
            } else {
                format!("{mines_left} left")
            };
            let mines_left_el = if mines_left < 0 {
                badge_pill(mines_text, BadgeVariant::Danger, theme).into_any_element()
            } else {
                div()
                    .text_size(px(text_px))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.text)
                    .child(mines_text)
                    .into_any_element()
            };
            let safe_text = if compact {
                format!("• {remaining_safe_tiles}")
            } else {
                format!("•  Safe: {remaining_safe_tiles}")
            };

            div()
                .flex()
                .items_center()
                .gap(px(if compact { 6.0 } else { 8.0 }))
                .child(inline_icon(InlineIcon::Mine, 15.0, theme.text, theme))
                .child(mines_left_el)
                .child(inline_icon(InlineIcon::Flag, 15.0, theme.text, theme))
                .child(
                    div()
                        .text_size(px(text_px))
                        .text_color(theme.text)
                        .child(format!("{flags_placed}/{total_mines}")),
                )
                .child(div().text_size(px(text_px)).text_color(theme.muted).child(safe_text))
                .into_any_element()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_viewport_layout_breakpoints() {
        assert_eq!(ViewportLayout::from_width(320.0), ViewportLayout::Compact);
        assert_eq!(ViewportLayout::from_width(412.0), ViewportLayout::Compact);
        assert_eq!(ViewportLayout::from_width(639.9), ViewportLayout::Compact);
        assert_eq!(ViewportLayout::from_width(640.0), ViewportLayout::Medium);
        assert_eq!(ViewportLayout::from_width(959.9), ViewportLayout::Medium);
        assert_eq!(ViewportLayout::from_width(960.0), ViewportLayout::Expanded);
        assert_eq!(ViewportLayout::from_width(1280.0), ViewportLayout::Expanded);

        assert!(ViewportLayout::Compact.is_compact());
        assert!(!ViewportLayout::Medium.is_compact());
        assert!(!ViewportLayout::Expanded.is_compact());
    }
}
