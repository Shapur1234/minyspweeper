//! Collapsible pattern rules and interactive pattern-editor sidebar

use gpui::{AnyElement, Context, FontWeight, MouseButton, div, prelude::*, px};
use minysweeper_lib::pattern::BuiltinRule;

use crate::{
    app::{EditorTapMode, Message, Minysweeper, Screen},
    patterns::{EditorPredicate, rule_action_tag},
    theme::{AppTheme, mix_hsla},
    view::{
        MinysweeperView, ViewportLayout,
        controls::{
            BadgeVariant, ButtonVariant, ButtonWidth, SliderWidth, action_button, badge_pill, card_surface,
            checkbox_control, horizontal_rule, icon_button, slider_control,
        },
        icons::InlineIcon,
    },
};

const SIDEBAR_WIDTH_EXPANDED: f32 = 348.0;
const SIDEBAR_WIDTH_MEDIUM: f32 = 300.0;
const EDITOR_TILE_SIZE: f32 = 32.0;

pub(crate) fn pattern_sidebar(
    app: &Minysweeper,
    theme: AppTheme,
    layout: ViewportLayout,
    cx: &mut Context<MinysweeperView>,
) -> AnyElement {
    let compact = layout.is_compact();
    let can_run = matches!(&app.screen, Screen::Game(board) if board.outcome.is_none());

    let mut container = div().id("pattern-sidebar").h_full().overflow_y_scroll().pr(px(2.0));
    container = match layout {
        ViewportLayout::Compact => container.w_full().flex_1().min_w_0(),
        ViewportLayout::Medium => container.w(px(SIDEBAR_WIDTH_MEDIUM)).flex_shrink_0(),
        ViewportLayout::Expanded => container.w(px(SIDEBAR_WIDTH_EXPANDED)).flex_shrink_0(),
    };

    let mut content = div().flex().flex_col().gap(px(10.0)).w_full();
    if layout.uses_rules_sheet() {
        content = content.child(action_button(
            "sidebar-back-to-board",
            "Back to Board",
            ButtonVariant::Primary,
            12.0,
            8.0,
            13.0,
            ButtonWidth::Fill,
            Some(Message::TogglePatternsSidebar),
            theme,
            cx,
        ));
    }

    container
        .child(
            content
                .child(builtins_section(app, can_run, compact, theme, cx))
                .child(editor_section(app, compact, theme, cx))
                .child(user_rules_section(app, can_run, compact, theme, cx)),
        )
        .into_any_element()
}

fn builtins_section(
    app: &Minysweeper,
    can_run: bool,
    compact: bool,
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
            compact,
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
            compact,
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
            compact,
            theme,
            cx,
        ))
        .into_any_element()
}

fn editor_tap_mode_row(tap_mode: EditorTapMode, theme: AppTheme, cx: &mut Context<MinysweeperView>) -> gpui::Div {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(6.0))
        .child(div().text_size(px(11.0)).text_color(theme.muted).child("Tap edits:"))
        .child(action_button(
            "editor-mode-predicate",
            "Cell Match",
            if tap_mode == EditorTapMode::Predicate {
                ButtonVariant::Primary
            } else {
                ButtonVariant::Secondary
            },
            8.0,
            4.0,
            11.0,
            ButtonWidth::Auto,
            Some(Message::SetEditorTapMode(EditorTapMode::Predicate)),
            theme,
            cx,
        ))
        .child(action_button(
            "editor-mode-action",
            "Action",
            if tap_mode == EditorTapMode::Action {
                ButtonVariant::Primary
            } else {
                ButtonVariant::Secondary
            },
            8.0,
            4.0,
            11.0,
            ButtonWidth::Auto,
            Some(Message::SetEditorTapMode(EditorTapMode::Action)),
            theme,
            cx,
        ))
}

fn editor_section(app: &Minysweeper, compact: bool, theme: AppTheme, cx: &mut Context<MinysweeperView>) -> AnyElement {
    let editor_width = app.editor.width.into_inner();
    let editor_height = app.editor.height.into_inner();
    let editor_dims = editor_dimensions_row(editor_width, editor_height, compact, theme, cx);
    let editor_grid = editor_tile_grid(app, editor_width, editor_height, theme, cx);
    let has_actions = app.editor.has_actions();

    let editor_controls = div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(8.0))
        .child(action_button(
            "editor-add-rule",
            "Add Rule",
            ButtonVariant::Primary,
            12.0,
            6.0,
            12.0,
            ButtonWidth::Auto,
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
            ButtonWidth::Auto,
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

    let hint = if compact {
        "Tap tiles to edit match (* . F ? # W C H R 0-8) or action"
    } else {
        "Left click: cell match (* . F ? # W C H R 0-8) • Right click: action"
    };

    card_surface(theme)
        .p(px(12.0))
        .w_full()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(section_heading("Pattern Editor", theme))
        .child(div().text_size(px(11.0)).text_color(theme.muted).child(hint))
        .child(editor_tap_mode_row(app.editor_tap_mode, theme, cx))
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
            container.child(div().text_size(px(11.0)).text_color(theme.muted).child(if compact {
                "Switch to Action mode and tap a tile to add an action"
            } else {
                "Right-click a tile (or switch to Action mode) to add an action"
            }))
        })
        .into_any_element()
}

fn editor_dimensions_row(
    editor_width: u8,
    editor_height: u8,
    compact: bool,
    theme: AppTheme,
    cx: &Context<MinysweeperView>,
) -> gpui::Div {
    let view = cx.entity();
    div()
        .w_full()
        .flex()
        .items_center()
        .gap(px(8.0))
        .child(
            div()
                .text_size(px(12.0))
                .text_color(theme.text)
                .flex_shrink_0()
                .child(format!("W: {editor_width}")),
        )
        .child(slider_control(
            "editor-slider-w",
            u16::from(editor_width),
            1,
            7,
            SliderWidth::Fill,
            compact,
            theme,
            view.clone(),
            |val| Message::SetEditorWidth(u8::try_from(val).unwrap_or(7)),
        ))
        .child(
            div()
                .text_size(px(12.0))
                .text_color(theme.text)
                .flex_shrink_0()
                .child(format!("H: {editor_height}")),
        )
        .child(slider_control(
            "editor-slider-h",
            u16::from(editor_height),
            1,
            7,
            SliderWidth::Fill,
            compact,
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
    let tap_mode = app.editor_tap_mode;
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
                                let msg = match tap_mode {
                                    EditorTapMode::Predicate => Message::CycleEditorPredicate { x, y },
                                    EditorTapMode::Action => Message::CycleEditorAction { x, y },
                                };
                                this.dispatch(msg, cx);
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
    compact: bool,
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
            .children(
                app.user_rules
                    .iter()
                    .map(|entry| user_rule_row(entry, counts.count_for(entry.id), can_run, compact, theme, cx)),
            )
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

fn user_rule_row(
    entry: &crate::patterns::UserRuleSummary,
    count: usize,
    can_run: bool,
    compact: bool,
    theme: AppTheme,
    cx: &mut Context<MinysweeperView>,
) -> gpui::Div {
    let id = entry.id;
    let actionable = can_run && count > 0;
    let auto_cb = checkbox_control(
        ("user-auto", id),
        "Auto",
        entry.auto,
        Message::ToggleUserRuleAuto {
            id,
            enabled: !entry.auto,
        },
        theme,
        cx,
    );
    let show_cb = checkbox_control(
        ("user-show", id),
        "Show",
        entry.highlight,
        Message::ToggleUserRuleHighlight {
            id,
            enabled: !entry.highlight,
        },
        theme,
        cx,
    );
    let run_btn = action_button(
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
        ButtonWidth::Auto,
        actionable.then_some(Message::RunUserRule(id)),
        theme,
        cx,
    );
    let del_btn = icon_button(
        ("user-del", id),
        InlineIcon::Close,
        11.0,
        ButtonVariant::Danger,
        Message::RemoveUserRule(id),
        theme,
        cx,
    );

    if compact {
        return compact_user_rule_card(&entry.name, count, auto_cb, show_cb, run_btn, del_btn, theme);
    }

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
        .child(auto_cb)
        .child(show_cb)
        .child(run_btn)
        .child(del_btn)
}

fn compact_user_rule_card(
    name: &str,
    count: usize,
    auto_cb: AnyElement,
    show_cb: AnyElement,
    run_btn: AnyElement,
    del_btn: AnyElement,
    theme: AppTheme,
) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .w_full()
        .p(px(8.0))
        .rounded(px(8.0))
        .bg(theme.surface)
        .border_1()
        .border_color(theme.tile)
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .w_full()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(13.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text)
                        .child(name.to_owned()),
                )
                .child(badge_pill(count.to_string(), BadgeVariant::Neutral, theme))
                .child(del_btn),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(10.0))
                .child(auto_cb)
                .child(show_cb)
                .child(run_btn),
        )
}

#[allow(clippy::too_many_arguments, reason = "compact built-in rule control row")]
fn builtin_rule_row(
    id_prefix: &'static str,
    rule: BuiltinRule,
    toggle: crate::patterns::RuleToggle,
    run_label: &'static str,
    match_count: usize,
    can_run: bool,
    compact: bool,
    theme: AppTheme,
    cx: &mut Context<MinysweeperView>,
) -> AnyElement {
    let actionable = can_run && match_count > 0;
    div()
        .flex()
        .flex_wrap()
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
            ButtonWidth::Fixed(if compact { 94.0 } else { 104.0 }),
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
