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
    app::{Message, Minysweeper, Screen, Shortcut},
    engine::{GameOutcome, spawn_engine_on},
    theme::AppTheme,
    view::{
        board::{BoardElement, BoardInteractionState},
        controls::{BadgeVariant, ButtonVariant, action_button_with_icon, badge_pill, header_surface},
        icons::{InlineIcon, inline_icon, loading_spinner},
    },
};

/// Bundled font family name registered on WebAssembly builds
#[cfg(target_arch = "wasm32")]
pub(crate) const WASM_FONT_FAMILY: &str = "Liberation Sans";

actions!(minysweeper, [Confirm, Back, Restart]);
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
        let app = Minysweeper::with_engine(engine);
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

    fn header_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        header_surface(self.theme)
            .px(px(12.0))
            .py(px(8.0))
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .flex_shrink_0()
            .child(self.header_left())
            .child(self.header_right(cx))
            .into_any_element()
    }

    fn header_left(&self) -> gpui::Div {
        let theme = self.theme;
        let mut left_items = div().flex().items_center().gap(px(12.0)).flex_shrink_0();

        match &self.app.screen {
            Screen::Menu => {
                left_items = left_items.child(
                    div()
                        .text_size(px(21.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(theme.text)
                        .child("Minysweeper"),
                );
            }
            Screen::Game(board) => {
                left_items = left_items.child(status_summary(board.status, board.mine_count, board.outcome, theme));

                #[cfg(feature = "solver")]
                if board.outcome.is_none() && self.app.show_probabilities {
                    if self.app.cached_probabilities.contradiction {
                        left_items =
                            left_items.child(badge_pill("Contradiction in flags", BadgeVariant::Danger, theme));
                    } else if let Some(outside) = self.app.cached_probabilities.outside {
                        left_items = left_items.child(badge_pill(
                            format!("Outside: {}", format_probability(outside)),
                            BadgeVariant::Neutral,
                            theme,
                        ));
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

    fn header_right(&self, cx: &mut Context<Self>) -> gpui::Div {
        let theme = self.theme;
        let mut right_items = div().flex().items_center().gap(px(8.0)).flex_shrink_0();

        #[cfg(feature = "solver")]
        if !matches!(self.app.screen, Screen::Menu) {
            right_items = right_items.child(checkbox_control(
                "header-probabilities",
                "Probabilities",
                self.app.show_probabilities,
                Message::ToggleProbabilities(!self.app.show_probabilities),
                theme,
                cx,
            ));
        }

        if let Screen::Game(board) = &self.app.screen {
            let restart_label = if board.outcome.is_some() {
                "Play Again"
            } else {
                "Restart"
            };
            right_items = right_items
                .child(action_button_with_icon(
                    "header-restart",
                    Some(InlineIcon::Restart),
                    restart_label,
                    ButtonVariant::Primary,
                    12.0,
                    6.0,
                    13.0,
                    None,
                    Some(Message::StartGame),
                    theme,
                    cx,
                ))
                .child(action_button_with_icon(
                    "header-menu",
                    Some(InlineIcon::Menu),
                    "Menu",
                    ButtonVariant::Secondary,
                    12.0,
                    6.0,
                    13.0,
                    None,
                    Some(Message::ReturnToMenu),
                    theme,
                    cx,
                ));

            #[cfg(feature = "pattern")]
            {
                let label = if self.app.show_patterns { "Hide Rules" } else { "Rules" };
                right_items = right_items.child(action_button_with_icon(
                    "header-rules",
                    Some(InlineIcon::Rules),
                    label,
                    ButtonVariant::Secondary,
                    12.0,
                    6.0,
                    13.0,
                    None,
                    Some(Message::TogglePatternsSidebar),
                    theme,
                    cx,
                ));
            }
        }

        right_items
    }
}

impl Render for MinysweeperView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme;
        let header = self.header_bar(cx);

        let body: AnyElement = match &self.app.screen {
            Screen::Menu => menu::menu_view(&self.app, theme, cx),
            Screen::Game(_) => div()
                .flex_1()
                .size_full()
                .min_w_0()
                .min_h_0()
                .child(BoardElement::new(cx.entity(), Rc::clone(&self.board_interaction)))
                .into_any_element(),
        };

        #[cfg(feature = "pattern")]
        let workspace: AnyElement = if self.app.show_patterns && matches!(self.app.screen, Screen::Game(_)) {
            div()
                .flex()
                .flex_1()
                .w_full()
                .min_h_0()
                .gap(px(12.0))
                .child(body)
                .child(sidebar::pattern_sidebar(&self.app, theme, cx))
                .into_any_element()
        } else {
            div().flex().flex_1().w_full().min_h_0().child(body).into_any_element()
        };

        #[cfg(not(feature = "pattern"))]
        let workspace: AnyElement = div().flex().flex_1().w_full().min_h_0().child(body).into_any_element();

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
            }));

        #[cfg(feature = "solver")]
        let root = root.on_action(cx.listener(|this, _: &ToggleProbabilities, _, cx| {
            this.dispatch(Message::KeyShortcut(Shortcut::ToggleProbabilities), cx);
        }));

        #[cfg(feature = "pattern")]
        let root = root.on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| {
            this.dispatch(Message::KeyShortcut(Shortcut::ToggleSidebar), cx);
        }));

        let root = root
            .flex()
            .flex_col()
            .size_full()
            .p(px(14.0))
            .gap(px(12.0))
            .bg(theme.surface)
            .text_color(theme.text)
            .child(header)
            .child(workspace);

        #[cfg(target_arch = "wasm32")]
        let root = root.font_family(WASM_FONT_FAMILY);

        root
    }
}

fn status_summary(status: GameStatus, total_mines: u16, outcome: Option<GameOutcome>, theme: AppTheme) -> AnyElement {
    match (outcome, status) {
        (Some(GameOutcome::Won), _) | (_, GameStatus::Won) => {
            let bg = theme.soft_tint(theme.success);
            let fg = theme.text_on(bg);
            div()
                .bg(bg)
                .text_color(fg)
                .border_1()
                .border_color(theme.success)
                .rounded(px(8.0))
                .px(px(10.0))
                .py(px(4.0))
                .flex()
                .items_center()
                .gap(px(6.0))
                .text_size(px(14.0))
                .font_weight(FontWeight::MEDIUM)
                .child(inline_icon(InlineIcon::Flag, 15.0, fg, theme))
                .child(format!("Victory — {total_mines} mines cleared"))
                .into_any_element()
        }
        (Some(GameOutcome::Lost { exploded_at }), _) | (_, GameStatus::Lost { exploded_at }) => {
            let bg = theme.soft_tint(theme.danger);
            let fg = theme.text_on(bg);
            div()
                .bg(bg)
                .text_color(fg)
                .border_1()
                .border_color(theme.danger)
                .rounded(px(8.0))
                .px(px(10.0))
                .py(px(4.0))
                .flex()
                .items_center()
                .gap(px(6.0))
                .text_size(px(14.0))
                .font_weight(FontWeight::MEDIUM)
                .child(inline_icon(InlineIcon::Mine, 15.0, fg, theme))
                .child(format!("Game Over — Detonated at {exploded_at}"))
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
            let mines_left_el = if mines_left < 0 {
                badge_pill(format!("{mines_left} left"), BadgeVariant::Danger, theme).into_any_element()
            } else {
                div()
                    .text_size(px(15.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.text)
                    .child(format!("{mines_left} left"))
                    .into_any_element()
            };

            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(inline_icon(InlineIcon::Mine, 15.0, theme.text, theme))
                .child(mines_left_el)
                .child(inline_icon(InlineIcon::Flag, 15.0, theme.text, theme))
                .child(
                    div()
                        .text_size(px(15.0))
                        .text_color(theme.text)
                        .child(format!("{flags_placed}/{total_mines}")),
                )
                .child(
                    div()
                        .text_size(px(15.0))
                        .text_color(theme.muted)
                        .child(format!("•  Safe: {remaining_safe_tiles}")),
                )
                .into_any_element()
        }
    }
}
