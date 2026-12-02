//! Crisp SVG vector graphics for Minesweeper tiles, status header, checkboxes, and buttons

use std::time::Duration;

use gpui::{
    AnyElement, App, Bounds, Hsla, Pixels, SharedString, TimedTransformation, Transformation, TransformationMatrix,
    Window, div, percentage, point, prelude::*, px, size, svg,
};

use crate::theme::{AppTheme, readable_hsla};

const MINE_BODY_SVG: &[u8] = include_bytes!("../../assets/icons/mine_body.svg");
const MINE_GLINT_SVG: &[u8] = include_bytes!("../../assets/icons/mine_glint.svg");
const MINE_EXPLODED_BODY_SVG: &[u8] = include_bytes!("../../assets/icons/mine_exploded_body.svg");
const FLAG_POLE_SVG: &[u8] = include_bytes!("../../assets/icons/flag_pole.svg");
const FLAG_PENNANT_SVG: &[u8] = include_bytes!("../../assets/icons/flag_pennant.svg");
const QUESTION_SVG: &[u8] = include_bytes!("../../assets/icons/question.svg");
const CROSS_SVG: &[u8] = include_bytes!("../../assets/icons/cross.svg");
#[cfg(any(feature = "pattern", feature = "solver"))]
const CHECK_SVG: &[u8] = include_bytes!("../../assets/icons/check.svg");
const RESTART_SVG: &[u8] = include_bytes!("../../assets/icons/restart.svg");
const MENU_SVG: &[u8] = include_bytes!("../../assets/icons/menu.svg");
#[cfg(feature = "pattern")]
const RULES_SVG: &[u8] = include_bytes!("../../assets/icons/rules.svg");
const SPINNER_TRACK_SVG: &[u8] = include_bytes!("../../assets/icons/spinner_track.svg");
const SPINNER_ARC_SVG: &[u8] = include_bytes!("../../assets/icons/spinner_arc.svg");

/// Inline UI vector icon kinds backed by embedded SVG assets
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum InlineIcon {
    Mine,
    Flag,
    Restart,
    Menu,
    #[cfg(feature = "pattern")]
    Rules,
    #[cfg(feature = "pattern")]
    Close,
}

/// Builds a square SVG icon element colored from the active [`AppTheme`]
pub(crate) fn inline_icon(kind: InlineIcon, icon_size: f32, color: Hsla, theme: AppTheme) -> AnyElement {
    let icon_px = px(icon_size);
    match kind {
        InlineIcon::Mine => div()
            .relative()
            .size(icon_px)
            .flex_shrink_0()
            .child(
                svg()
                    .absolute()
                    .inset_0()
                    .size(icon_px)
                    .data(MINE_BODY_SVG)
                    .text_color(color),
            )
            .child(
                svg()
                    .absolute()
                    .inset_0()
                    .size(icon_px)
                    .data(MINE_GLINT_SVG)
                    .text_color(theme.panel),
            )
            .into_any_element(),
        InlineIcon::Flag => {
            let pennant_color = readable_hsla(theme.panel, theme.danger);
            div()
                .relative()
                .size(icon_px)
                .flex_shrink_0()
                .child(
                    svg()
                        .absolute()
                        .inset_0()
                        .size(icon_px)
                        .data(FLAG_POLE_SVG)
                        .text_color(color),
                )
                .child(
                    svg()
                        .absolute()
                        .inset_0()
                        .size(icon_px)
                        .data(FLAG_PENNANT_SVG)
                        .text_color(pennant_color),
                )
                .into_any_element()
        }
        InlineIcon::Restart => svg()
            .size(icon_px)
            .flex_shrink_0()
            .data(RESTART_SVG)
            .text_color(color)
            .into_any_element(),
        InlineIcon::Menu => svg()
            .size(icon_px)
            .flex_shrink_0()
            .data(MENU_SVG)
            .text_color(color)
            .into_any_element(),
        #[cfg(feature = "pattern")]
        InlineIcon::Rules => svg()
            .size(icon_px)
            .flex_shrink_0()
            .data(RULES_SVG)
            .text_color(color)
            .into_any_element(),
        #[cfg(feature = "pattern")]
        InlineIcon::Close => svg()
            .size(icon_px)
            .flex_shrink_0()
            .data(CROSS_SVG)
            .text_color(color)
            .into_any_element(),
    }
}

/// Builds a crisp SVG checkmark element for checkboxes
#[cfg(any(feature = "pattern", feature = "solver"))]
pub(crate) fn checkmark_icon(icon_size: f32, color: Hsla) -> AnyElement {
    svg()
        .size(px(icon_size))
        .flex_shrink_0()
        .data(CHECK_SVG)
        .text_color(color)
        .into_any_element()
}

/// Builds a GPU-animated circular vector spinner shown while the engine worker is busy
pub(crate) fn loading_spinner(spinner_size: f32, theme: AppTheme) -> AnyElement {
    let side = px(spinner_size);
    div()
        .relative()
        .size(side)
        .flex_shrink_0()
        .child(
            svg()
                .absolute()
                .inset_0()
                .size(side)
                .data(SPINNER_TRACK_SVG)
                .text_color(theme.tile),
        )
        .child(
            svg()
                .absolute()
                .inset_0()
                .size(side)
                .data(SPINNER_ARC_SVG)
                .text_color(theme.primary)
                .with_timed_transformation(
                    TimedTransformation::new(Duration::from_millis(750))
                        .from(Transformation::rotate(percentage(0.0)))
                        .to(Transformation::rotate(percentage(1.0))),
                ),
        )
        .into_any_element()
}

/// Paints a crisp two-tone flag SVG inside `bounds`
pub(crate) fn draw_flag(window: &mut Window, cx: &App, bounds: Bounds<Pixels>, flag_color: Hsla, pole_color: Hsla) {
    let icon_bounds = inset_square_bounds(bounds, 0.78);
    paint_asset(
        window,
        cx,
        icon_bounds,
        "icons/flag_pole.svg",
        FLAG_POLE_SVG,
        pole_color,
    );
    paint_asset(
        window,
        cx,
        icon_bounds,
        "icons/flag_pennant.svg",
        FLAG_PENNANT_SVG,
        flag_color,
    );
}

/// Paints a spoked naval mine SVG (or starburst detonated mine) inside `bounds`
pub(crate) fn draw_mine(
    window: &mut Window,
    cx: &App,
    bounds: Bounds<Pixels>,
    body_color: Hsla,
    glint_color: Hsla,
    exploded: bool,
) {
    let icon_bounds = inset_square_bounds(bounds, if exploded { 0.84 } else { 0.78 });
    if exploded {
        paint_asset(
            window,
            cx,
            icon_bounds,
            "icons/mine_exploded_body.svg",
            MINE_EXPLODED_BODY_SVG,
            body_color,
        );
    } else {
        paint_asset(
            window,
            cx,
            icon_bounds,
            "icons/mine_body.svg",
            MINE_BODY_SVG,
            body_color,
        );
    }
    paint_asset(
        window,
        cx,
        icon_bounds,
        "icons/mine_glint.svg",
        MINE_GLINT_SVG,
        glint_color,
    );
}

/// Paints a flagged tile crossed out with an `X` for false flags at game over
pub(crate) fn draw_wrong_flag(
    window: &mut Window,
    cx: &App,
    bounds: Bounds<Pixels>,
    flag_color: Hsla,
    pole_color: Hsla,
    cross_color: Hsla,
) {
    draw_flag(window, cx, bounds, flag_color, pole_color);
    let cross_bounds = inset_square_bounds(bounds, 0.76);
    paint_asset(window, cx, cross_bounds, "icons/cross.svg", CROSS_SVG, cross_color);
}

/// Paints a rounded question-mark SVG glyph inside `bounds`
pub(crate) fn draw_question(window: &mut Window, cx: &App, bounds: Bounds<Pixels>, color: Hsla) {
    let icon_bounds = inset_square_bounds(bounds, 0.74);
    paint_asset(window, cx, icon_bounds, "icons/question.svg", QUESTION_SVG, color);
}

fn inset_square_bounds(bounds: Bounds<Pixels>, scale: f32) -> Bounds<Pixels> {
    let width = f32::from(bounds.size.width);
    let height = f32::from(bounds.size.height);
    let side = (width.min(height) * scale).max(2.0);
    let ox = f32::from(bounds.origin.x) + (width - side) * 0.5;
    let oy = f32::from(bounds.origin.y) + (height - side) * 0.5;
    Bounds::new(point(px(ox), px(oy)), size(px(side), px(side)))
}

fn paint_asset(
    window: &mut Window,
    cx: &App,
    bounds: Bounds<Pixels>,
    cache_key: &'static str,
    svg_bytes: &'static [u8],
    color: Hsla,
) {
    let _ = window.paint_svg(
        bounds,
        SharedString::new_static(cache_key),
        Some(svg_bytes),
        TransformationMatrix::unit(),
        color,
        cx,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_embedded_svg_assets_have_valid_headers_and_viewbox() {
        let assets: &[(&str, &[u8])] = &[
            ("mine_body", MINE_BODY_SVG),
            ("mine_glint", MINE_GLINT_SVG),
            ("mine_exploded_body", MINE_EXPLODED_BODY_SVG),
            ("flag_pole", FLAG_POLE_SVG),
            ("flag_pennant", FLAG_PENNANT_SVG),
            ("question", QUESTION_SVG),
            ("cross", CROSS_SVG),
            #[cfg(any(feature = "pattern", feature = "solver"))]
            ("check", CHECK_SVG),
            ("restart", RESTART_SVG),
            ("menu", MENU_SVG),
            #[cfg(feature = "pattern")]
            ("rules", RULES_SVG),
            ("spinner_track", SPINNER_TRACK_SVG),
            ("spinner_arc", SPINNER_ARC_SVG),
        ];

        for &(name, bytes) in assets {
            let text = std::str::from_utf8(bytes).unwrap_or_else(|_| panic!("{name} must be UTF-8"));
            assert!(text.contains("<svg"), "{name} missing <svg root");
            assert!(text.contains("viewBox=\"0 0 24 24\""), "{name} missing 24x24 viewBox");
            assert!(text.contains("</svg>"), "{name} missing closing </svg>");
        }

        let app_icon = include_str!("../../assets/icon.svg");
        assert!(app_icon.contains("<svg"), "app icon missing <svg root");
        assert!(
            app_icon.contains("viewBox=\"0 0 128 128\""),
            "app icon missing 128x128 viewBox"
        );
        assert!(app_icon.contains("</svg>"), "app icon missing closing </svg>");
    }
}
