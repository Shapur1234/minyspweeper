//! Collapsible pattern rules and interactive pattern-editor sidebar

use gpui::{AnyElement, Context, FontWeight, MouseButton, div, prelude::*, px};
use minysweeper_lib::pattern::BuiltinRule;

use crate::{
    app::{Message, Minysweeper, Screen},
    patterns::{EditorPredicate, rule_action_tag},
    theme::{AppTheme, mix_hsla},
    view::{
        MinysweeperView,
        controls::{
            BadgeVariant, ButtonVariant, action_button, badge_pill, card_surface, checkbox_control, horizontal_rule,
            icon_button, slider_control,
        },
        icons::InlineIcon,
    },
};

const SIDEBAR_WIDTH: f32 = 348.0;
const EDITOR_TILE_SIZE: f32 = 32.0;

pub(crate) fn pattern_sidebar(app: &Minysweeper, theme: AppTheme, cx: &mut Context<MinysweeperView>) -> AnyElement {
    let can_run = matches!(&app.screen, Screen::Game(board) if board.outcome.is_none());

    div()
        .id("pattern-sidebar")
        .w(px(SIDEBAR_WIDTH))
        .h_full()
        .flex_shrink_0()
        .overflow_y_scroll()
        .pr(px(2.0))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(10.0))
                .w_full()
                .child(builtins_section(app, can_run, theme, cx))
                .child(editor_section(app, theme, cx))
                .child(user_rules_section(app, can_run, theme, cx)),
        )
        .into_any_element()
}

fn builtins_section(
    app: &Minysweeper,
    can_run: bool,
    theme: AppTheme,
    cx: &mut Context<MinysweeperView>,
) -> AnyElement {
    let counts = &app.cached_match_counts;
    card_surface(theme)
        .p(px(12.0))
        .w_full()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(section_heading("Built-in Rules", theme))
        .child(builtin_rule_row(
            "builtin-flood",
            BuiltinRule::FloodFill,
            app.builtins.get(BuiltinRule::FloodFill),
            "Flood (0)",
            counts.flood,
            can_run,
            theme,
            cx,
        ))
        .child(builtin_rule_row(
            "builtin-chord",
            BuiltinRule::Chord,
            app.builtins.get(BuiltinRule::Chord),
            "Chord (1-7)",
            counts.chord,
            can_run,
            theme,
            cx,
        ))
        .child(builtin_rule_row(
            "builtin-flag",
            BuiltinRule::FlagClearMines,
            app.builtins.get(BuiltinRule::FlagClearMines),
            "Flag Mines",
            counts.flag_mines,
            can_run,
            theme,
            cx,
        ))
        .into_any_element()
}

fn editor_section(app: &Minysweeper, theme: AppTheme, cx: &mut Context<MinysweeperView>) -> AnyElement {
    let editor_width = app.editor.width.into_inner();
    let editor_height = app.editor.height.into_inner();
    let editor_dims = editor_dimensions_row(editor_width, editor_height, theme, cx);
    let editor_grid = editor_tile_grid(app, editor_width, editor_height, theme, cx);
    let has_actions = app.editor.has_actions();

    let editor_controls = div()
        .flex()
        .items_center()
        .gap(px(8.0))
        .child(action_button(
            "editor-add-rule",
            "Add Rule",
            ButtonVariant::Primary,
            12.0,
            6.0,
            12.0,
            None,
            has_actions.then_some(Message::AddUserRule),
            theme,
            cx,
        ))
        .child(action_button(
            "editor-clear",
            "Clear",
            ButtonVariant::Secondary,
            10.0,
            6.0,
            12.0,
            None,
            Some(Message::ClearEditor),
            theme,
            cx,
        ))
        .child(checkbox_control(
            "editor-preview",
            "Preview",
            app.editor.preview,
            Message::ToggleEditorPreview(!app.editor.preview),
            theme,
            cx,
        ));

    card_surface(theme)
        .p(px(12.0))
        .w_full()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(section_heading("Pattern Editor", theme))
        .child(
            div()
                .text_size(px(11.0))
                .text_color(theme.muted)
                .child("Left click: cell match (* . F ? # W C H R 0-8) • Right click: action"),
        )
        .child(editor_dims)
        .child(
            div().w_full().flex().justify_center().child(
                div()
                    .p(px(8.0))
                    .rounded(px(8.0))
                    .bg(theme.surface)
                    .border_1()
                    .border_color(theme.tile)
                    .child(editor_grid),
            ),
        )
        .child(editor_controls)
        .when(!has_actions, |container| {
            container.child(
                div()
                    .text_size(px(11.0))
                    .text_color(theme.muted)
                    .child("Right-click a tile to add an action"),
            )
        })
        .into_any_element()
}

fn editor_dimensions_row(
    editor_width: u8,
    editor_height: u8,
    theme: AppTheme,
    cx: &Context<MinysweeperView>,
) -> gpui::Div {
    let view = cx.entity();
    div()
        .flex()
        .items_center()
        .gap(px(8.0))
        .child(
            div()
                .text_size(px(12.0))
                .text_color(theme.text)
                .child(format!("W: {editor_width}")),
        )
        .child(slider_control(
            "editor-slider-w",
            u16::from(editor_width),
            1,
            7,
            82.0,
            theme,
            view.clone(),
            |val| Message::SetEditorWidth(u8::try_from(val).unwrap_or(7)),
        ))
        .child(
            div()
                .text_size(px(12.0))
                .text_color(theme.text)
                .child(format!("H: {editor_height}")),
        )
        .child(slider_control(
            "editor-slider-h",
            u16::from(editor_height),
            1,
            7,
            82.0,
            theme,
            view,
            |val| Message::SetEditorHeight(u8::try_from(val).unwrap_or(7)),
        ))
}

fn editor_tile_grid(
    app: &Minysweeper,
    editor_width: u8,
    editor_height: u8,
    theme: AppTheme,
    cx: &mut Context<MinysweeperView>,
) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .children((0..usize::from(editor_height)).map(|y| {
            div()
                .flex()
                .gap(px(4.0))
                .children((0..usize::from(editor_width)).map(|x| {
                    let pred = app.editor.predicates[y][x];
                    let act = app.editor.actions[y][x];
                    let label = match rule_action_tag(act) {
                        "" => String::from(pred.label()),
                        tag => format!("{}:{tag}", pred.label()),
                    };
                    let (bg, border, border_width, text_color) =
                        theme.editor_tile_colors(act, pred == EditorPredicate::Any);
                    let hover_bg = mix_hsla(bg, theme.border, 0.22);
                    let tile_idx = y * 7 + x;

                    div()
                        .id(("editor-tile", tile_idx))
                        .size(px(EDITOR_TILE_SIZE))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(5.0))
                        .bg(bg)
                        .border(px(border_width))
                        .border_color(border)
                        .text_color(text_color)
                        .text_size(px(12.0))
                        .font_weight(FontWeight::MEDIUM)
                        .cursor_pointer()
                        .hover(move |style| style.bg(hover_bg))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| {
                                this.dispatch(Message::CycleEditorPredicate { x, y }, cx);
                            }),
                        )
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |this, _, _, cx| {
                                this.dispatch(Message::CycleEditorAction { x, y }, cx);
                            }),
                        )
                        .child(label)
                }))
        }))
}

fn user_rules_section(
    app: &Minysweeper,
    can_run: bool,
    theme: AppTheme,
    cx: &mut Context<MinysweeperView>,
) -> AnyElement {
    let counts = &app.cached_match_counts;
    let body = if app.user_rules.is_empty() {
        div()
            .text_size(px(12.0))
            .text_color(theme.muted)
            .child("No rules yet — create one above")
            .into_any_element()
    } else {
        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .w_full()
            .children(app.user_rules.iter().map(|entry| {
                let id = entry.id;
                let count = counts.count_for(id);
                let actionable = can_run && count > 0;

                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .w_full()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .text_size(px(12.0))
                            .text_color(theme.text)
                            .child(entry.name.to_string()),
                    )
                    .child(badge_pill(count.to_string(), BadgeVariant::Neutral, theme))
                    .child(checkbox_control(
                        ("user-auto", id),
                        "Auto",
                        entry.auto,
                        Message::ToggleUserRuleAuto {
                            id,
                            enabled: !entry.auto,
                        },
                        theme,
                        cx,
                    ))
                    .child(checkbox_control(
                        ("user-show", id),
                        "Show",
                        entry.highlight,
                        Message::ToggleUserRuleHighlight {
                            id,
                            enabled: !entry.highlight,
                        },
                        theme,
                        cx,
                    ))
                    .child(action_button(
                        ("user-run", id),
                        "Run",
                        if actionable {
                            ButtonVariant::Primary
                        } else {
                            ButtonVariant::Secondary
                        },
                        8.0,
                        4.0,
                        12.0,
                        None,
                        actionable.then_some(Message::RunUserRule(id)),
                        theme,
                        cx,
                    ))
                    .child(icon_button(
                        ("user-del", id),
                        InlineIcon::Close,
                        11.0,
                        ButtonVariant::Danger,
                        Message::RemoveUserRule(id),
                        theme,
                        cx,
                    ))
            }))
            .into_any_element()
    };

    card_surface(theme)
        .p(px(12.0))
        .w_full()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(section_heading("Rule Library", theme))
        .child(horizontal_rule(theme))
        .child(body)
        .into_any_element()
}

#[allow(clippy::too_many_arguments, reason = "compact built-in rule control row")]
fn builtin_rule_row(
    id_prefix: &'static str,
    rule: BuiltinRule,
    toggle: crate::patterns::RuleToggle,
    run_label: &'static str,
    match_count: usize,
    can_run: bool,
    theme: AppTheme,
    cx: &mut Context<MinysweeperView>,
) -> AnyElement {
    let actionable = can_run && match_count > 0;
    div()
        .flex()
        .items_center()
        .gap(px(8.0))
        .w_full()
        .child(action_button(
            (id_prefix, 0usize),
            run_label,
            if actionable {
                ButtonVariant::Primary
            } else {
                ButtonVariant::Secondary
            },
            10.0,
            4.0,
            12.0,
            Some(104.0),
            actionable.then_some(Message::RunBuiltin(rule)),
            theme,
            cx,
        ))
        .child(badge_pill(match_count.to_string(), BadgeVariant::Neutral, theme))
        .child(checkbox_control(
            (id_prefix, 1usize),
            "Auto",
            toggle.auto,
            Message::SetBuiltinAuto {
                rule,
                enabled: !toggle.auto,
            },
            theme,
            cx,
        ))
        .child(checkbox_control(
            (id_prefix, 2usize),
            "Show",
            toggle.highlight,
            Message::SetBuiltinHighlight {
                rule,
                enabled: !toggle.highlight,
            },
            theme,
            cx,
        ))
        .into_any_element()
}

fn section_heading(title: &'static str, theme: AppTheme) -> gpui::Div {
    div()
        .text_size(px(15.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme.text)
        .child(title)
}
