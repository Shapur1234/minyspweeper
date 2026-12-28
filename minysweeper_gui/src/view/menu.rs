//! New game configuration menu view

use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use crate::{
    app::{Message, Minysweeper},
    setup::Preset,
    theme::AppTheme,
    view::{
        MinysweeperView, ViewportLayout,
        controls::{
            ButtonVariant, ButtonWidth, SliderWidth, action_button, card_surface, horizontal_rule, slider_control,
        },
    },
};

pub(crate) fn menu_view(
    app: &Minysweeper,
    theme: AppTheme,
    layout: ViewportLayout,
    cx: &mut Context<MinysweeperView>,
) -> AnyElement {
    let compact = layout.is_compact();
    let width = app.setup.width.into_inner();
    let height = app.setup.height.into_inner();
    let cell_count = app.setup.cell_count();
    let active_preset = app.setup.active_preset();

    let presets = div()
        .flex()
        .when(compact, |el| el.flex_col().w_full())
        .when(!compact, |el| el.flex_wrap().items_center().justify_center())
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
                if compact { 10.0 } else { 8.0 },
                if compact { 14.0 } else { 13.0 },
                if compact { ButtonWidth::Fill } else { ButtonWidth::Auto },
                Some(Message::ApplyPreset(preset)),
                theme,
                cx,
            )
        }));

    let card = card_surface(theme)
        .w_full()
        .max_w(px(560.0))
        .p(px(if compact { 16.0 } else { 28.0 }))
        .flex()
        .flex_col()
        .items_center()
        .gap(px(if compact { 12.0 } else { 16.0 }))
        .child(
            div()
                .text_size(px(if compact { 22.0 } else { 26.0 }))
                .font_weight(FontWeight::BOLD)
                .text_color(theme.text)
                .child("New Game"),
        )
        .child(
            div()
                .w_full()
                .text_center()
                .text_size(px(13.0))
                .text_color(theme.muted)
                .child(format!(
                    "{width}×{height} • {cell_count} tiles — Choose a preset or tune dimensions"
                )),
        )
        .child(presets)
        .child(horizontal_rule(theme))
        .child(setup_sliders(app, theme, compact, cx))
        .child(action_button(
            "start-game-btn",
            "Start Game",
            ButtonVariant::Primary,
            32.0,
            if compact { 12.0 } else { 11.0 },
            16.0,
            if compact { ButtonWidth::Fill } else { ButtonWidth::Auto },
            Some(Message::StartGame),
            theme,
            cx,
        ))
        .child(shortcuts_legend(theme, compact));

    div()
        .id("menu-scroll-container")
        .flex_1()
        .size_full()
        .min_h_0()
        .overflow_y_scroll()
        .child(
            div()
                .w_full()
                .min_h_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .py(px(if compact { 4.0 } else { 12.0 }))
                .child(card),
        )
        .into_any_element()
}

fn setup_sliders(app: &Minysweeper, theme: AppTheme, compact: bool, cx: &Context<MinysweeperView>) -> gpui::Div {
    let width = app.setup.width.into_inner();
    let height = app.setup.height.into_inner();
    let max_mines = app.setup.max_mines();
    let density_percent = (app.setup.mine_density() * 100.0).round();
    let view = cx.entity();
    let slider_width = if compact {
        SliderWidth::Fill
    } else {
        SliderWidth::Fixed(240.0)
    };

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(if compact { 10.0 } else { 12.0 }))
        .child(slider_row(
            format!("Width: {width}"),
            slider_control(
                "slider-width",
                u16::from(width),
                5,
                50,
                slider_width,
                compact,
                theme,
                view.clone(),
                |val| Message::SetWidth(u8::try_from(val).unwrap_or(50)),
            ),
            compact,
            theme,
        ))
        .child(slider_row(
            format!("Height: {height}"),
            slider_control(
                "slider-height",
                u16::from(height),
                5,
                50,
                slider_width,
                compact,
                theme,
                view.clone(),
                |val| Message::SetHeight(u8::try_from(val).unwrap_or(50)),
            ),
            compact,
            theme,
        ))
        .child(slider_row(
            format!("Mines: {} / {max_mines} ({density_percent:.0}%)", app.setup.mine_count),
            slider_control(
                "slider-mines",
                app.setup.mine_count,
                0,
                max_mines,
                slider_width,
                compact,
                theme,
                view,
                Message::SetMines,
            ),
            compact,
            theme,
        ))
}

fn shortcuts_legend(theme: AppTheme, compact: bool) -> gpui::Div {
    if compact {
        return div()
            .w_full()
            .text_center()
            .text_size(px(12.0))
            .text_color(theme.muted)
            .child("Tap: Reveal / Chord  •  Use Flag mode to mark mines  •  Zoom & drag for large boards");
    }

    let shortcuts_text = [
        Some("Enter: Start"),
        Some("R: Restart"),
        Some("F: Flag Mode"),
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
        .w_full()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(4.0))
        .child(
            div()
                .w_full()
                .text_center()
                .text_size(px(12.0))
                .text_color(theme.muted)
                .child("Left click: Reveal / Chord  •  Right click: Flag / ?  •  Middle click: Flag mines"),
        )
        .child(
            div()
                .w_full()
                .text_center()
                .text_size(px(11.0))
                .text_color(theme.muted)
                .child(shortcuts_text),
        )
}

fn slider_row(label: String, slider: AnyElement, compact: bool, theme: AppTheme) -> gpui::Div {
    if compact {
        return div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(div().text_size(px(14.0)).text_color(theme.text).child(label))
            .child(slider);
    }

    div()
        .w_full()
        .flex()
        .items_center()
        .justify_center()
        .gap(px(12.0))
        .child(
            div()
                .w(px(195.0))
                .flex_shrink_0()
                .text_size(px(14.0))
                .text_color(theme.text)
                .child(label),
        )
        .child(slider)
}
