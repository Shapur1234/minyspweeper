//! New game configuration menu view

use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use crate::{
    app::{Message, Minysweeper},
    setup::Preset,
    theme::AppTheme,
    view::{
        MinysweeperView,
        controls::{ButtonVariant, action_button, card_surface, horizontal_rule, slider_control},
    },
};

pub(crate) fn menu_view(app: &Minysweeper, theme: AppTheme, cx: &mut Context<MinysweeperView>) -> AnyElement {
    let width = app.setup.width.into_inner();
    let height = app.setup.height.into_inner();
    let cell_count = app.setup.cell_count();
    let active_preset = app.setup.active_preset();

    let presets = div()
        .flex()
        .items_center()
        .gap(px(8.0))
        .children(Preset::ALL.into_iter().enumerate().map(|(index, preset)| {
            let variant = if active_preset == Some(preset) {
                ButtonVariant::Primary
            } else {
                ButtonVariant::Secondary
            };
            action_button(
                ("preset-btn", index),
                preset.label(),
                variant,
                14.0,
                8.0,
                13.0,
                None,
                Some(Message::ApplyPreset(preset)),
                theme,
                cx,
            )
        }));

    let card = card_surface(theme)
        .p(px(28.0))
        .flex()
        .flex_col()
        .items_center()
        .gap(px(16.0))
        .child(
            div()
                .text_size(px(26.0))
                .font_weight(FontWeight::BOLD)
                .text_color(theme.text)
                .child("New Game"),
        )
        .child(div().text_size(px(13.0)).text_color(theme.muted).child(format!(
            "{width}×{height} • {cell_count} tiles — Choose a preset or tune dimensions"
        )))
        .child(presets)
        .child(horizontal_rule(theme))
        .child(setup_sliders(app, theme, cx))
        .child(action_button(
            "start-game-btn",
            "Start Game",
            ButtonVariant::Primary,
            32.0,
            11.0,
            16.0,
            None,
            Some(Message::StartGame),
            theme,
            cx,
        ))
        .child(shortcuts_legend(theme));

    div()
        .flex()
        .flex_1()
        .size_full()
        .items_center()
        .justify_center()
        .child(card)
        .into_any_element()
}

fn setup_sliders(app: &Minysweeper, theme: AppTheme, cx: &Context<MinysweeperView>) -> gpui::Div {
    let width = app.setup.width.into_inner();
    let height = app.setup.height.into_inner();
    let max_mines = app.setup.max_mines();
    let density_percent = (app.setup.mine_density() * 100.0).round();
    let view = cx.entity();

    div()
        .flex()
        .flex_col()
        .gap(px(12.0))
        .child(slider_row(
            format!("Width: {width}"),
            slider_control(
                "slider-width",
                u16::from(width),
                5,
                50,
                240.0,
                theme,
                view.clone(),
                |val| Message::SetWidth(u8::try_from(val).unwrap_or(50)),
            ),
            theme,
        ))
        .child(slider_row(
            format!("Height: {height}"),
            slider_control(
                "slider-height",
                u16::from(height),
                5,
                50,
                240.0,
                theme,
                view.clone(),
                |val| Message::SetHeight(u8::try_from(val).unwrap_or(50)),
            ),
            theme,
        ))
        .child(slider_row(
            format!("Mines: {} / {max_mines} ({density_percent:.0}%)", app.setup.mine_count),
            slider_control(
                "slider-mines",
                app.setup.mine_count,
                0,
                max_mines,
                240.0,
                theme,
                view,
                Message::SetMines,
            ),
            theme,
        ))
}

fn shortcuts_legend(theme: AppTheme) -> gpui::Div {
    let shortcuts_text = [
        Some("Enter: Start"),
        Some("R: Restart"),
        #[cfg(feature = "solver")]
        Some("P: Probabilities"),
        #[cfg(feature = "pattern")]
        Some("S: Rules"),
        Some("Esc: Menu"),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join("  •  ");

    div()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(4.0))
        .child(
            div()
                .text_size(px(12.0))
                .text_color(theme.muted)
                .child("Left click: Reveal / Chord  •  Right click: Flag / ?  •  Middle click: Flag mines"),
        )
        .child(div().text_size(px(11.0)).text_color(theme.muted).child(shortcuts_text))
}

fn slider_row(label: String, slider: AnyElement, theme: AppTheme) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .gap(px(12.0))
        .child(
            div()
                .w(px(195.0))
                .text_size(px(14.0))
                .text_color(theme.text)
                .child(label),
        )
        .child(slider)
}
