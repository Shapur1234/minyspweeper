//! Theme-aware GPUI buttons, checkboxes, self-contained sliders, cards, and badges

use std::{cell::Cell, panic, rc::Rc};

use gpui::{
    AnyElement, App, BorderStyle, Bounds, BoxShadow, Context, Corners, CursorStyle, DispatchPhase, Div, Edges, Element,
    ElementId, Entity, GlobalElementId, Hitbox, HitboxBehavior, Hsla, InspectorElementId, LayoutId, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, SharedString, Style, Window, div, point, prelude::*, px,
    quad, relative, size,
};

#[cfg(any(feature = "pattern", feature = "solver"))]
use crate::view::icons::checkmark_icon;
use crate::{
    app::Message,
    theme::{AppTheme, mix_hsla},
    view::{
        MinysweeperView,
        icons::{InlineIcon, inline_icon},
    },
};

/// Visual tone for clickable action buttons
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ButtonVariant {
    Primary,
    Secondary,
    #[cfg(feature = "pattern")]
    Danger,
}

/// Visual tone for inline status and count pills
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BadgeVariant {
    #[cfg(any(feature = "pattern", feature = "solver"))]
    Neutral,
    Danger,
}

/// Elevated card surface derived from the active [`AppTheme`]
pub(crate) fn card_surface(theme: AppTheme) -> Div {
    div()
        .bg(theme.panel)
        .border_1()
        .border_color(theme.tile)
        .rounded(px(12.0))
        .shadow(vec![BoxShadow {
            color: gpui::black().alpha(0.14),
            offset: point(px(0.0), px(2.0)),
            blur_radius: px(10.0),
            spread_radius: px(0.0),
            inset: false,
        }])
}

/// Top header bar surface derived from the active [`AppTheme`]
pub(crate) fn header_surface(theme: AppTheme) -> Div {
    div()
        .bg(theme.panel)
        .border_1()
        .border_color(theme.tile)
        .rounded(px(10.0))
}

/// Horizontal hairline divider
pub(crate) fn horizontal_rule(theme: AppTheme) -> Div {
    div().w_full().h(px(1.0)).bg(theme.tile)
}

/// Compact pill badge displaying counts, solver telemetry, or status notices
pub(crate) fn badge_pill(label: impl Into<SharedString>, variant: BadgeVariant, theme: AppTheme) -> Div {
    let (bg, fg, border, radius, pad_x, pad_y, font_size) = match variant {
        #[cfg(any(feature = "pattern", feature = "solver"))]
        BadgeVariant::Neutral => (
            theme.tile,
            theme.text_on(theme.tile),
            gpui::transparent_black(),
            6.0,
            7.0,
            2.0,
            11.0,
        ),
        BadgeVariant::Danger => {
            let tint = theme.soft_tint(theme.danger);
            (tint, theme.text_on(tint), theme.danger, 8.0, 8.0, 4.0, 12.0)
        }
    };

    div()
        .bg(bg)
        .text_color(fg)
        .border_1()
        .border_color(border)
        .rounded(px(radius))
        .px(px(pad_x))
        .py(px(pad_y))
        .text_size(px(font_size))
        .flex_shrink_0()
        .child(label.into())
}

/// Horizontal sizing mode for action buttons
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum ButtonWidth {
    Auto,
    #[cfg(feature = "pattern")]
    Fixed(f32),
    Fill,
}

/// Horizontal sizing mode for [`slider_control`]
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum SliderWidth {
    Fixed(f32),
    Fill,
}

/// Styled push button dispatching `message` on click when enabled, with an optional leading icon
#[allow(clippy::too_many_arguments, reason = "compact reusable GPUI button constructor")]
pub(crate) fn action_button_with_icon(
    id: impl Into<ElementId>,
    icon: Option<InlineIcon>,
    label: impl Into<SharedString>,
    variant: ButtonVariant,
    pad_x: f32,
    pad_y: f32,
    font_size: f32,
    width: ButtonWidth,
    message: Option<Message>,
    theme: AppTheme,
    cx: &mut Context<MinysweeperView>,
) -> AnyElement {
    let enabled = message.is_some();
    let (bg, hover_bg, active_bg, fg, border) = button_palette(variant, enabled, theme);

    let mut button = div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .gap(px(6.0))
        .px(px(pad_x))
        .py(px(pad_y))
        .rounded(px(7.0))
        .border_1()
        .border_color(border)
        .bg(bg)
        .text_color(fg)
        .text_size(px(font_size))
        .flex_shrink_0();

    if let Some(kind) = icon {
        button = button.child(inline_icon(kind, (font_size + 1.0).clamp(12.0, 16.0), fg, theme));
    }
    button = button.child(label.into());

    match width {
        ButtonWidth::Auto => {}
        #[cfg(feature = "pattern")]
        ButtonWidth::Fixed(w) => button = button.w(px(w)),
        ButtonWidth::Fill => button = button.w_full(),
    }

    if let Some(msg) = message {
        button = button
            .cursor_pointer()
            .hover(move |style| style.bg(hover_bg))
            .active(move |style| style.bg(active_bg))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.dispatch(msg.clone(), cx);
            }));
    }

    button.into_any_element()
}

/// Styled push button dispatching `message` on click when enabled
#[allow(clippy::too_many_arguments, reason = "compact reusable GPUI button constructor")]
pub(crate) fn action_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    variant: ButtonVariant,
    pad_x: f32,
    pad_y: f32,
    font_size: f32,
    width: ButtonWidth,
    message: Option<Message>,
    theme: AppTheme,
    cx: &mut Context<MinysweeperView>,
) -> AnyElement {
    action_button_with_icon(
        id, None, label, variant, pad_x, pad_y, font_size, width, message, theme, cx,
    )
}

/// Square icon-only button (e.g. delete rule)
#[cfg(feature = "pattern")]
pub(crate) fn icon_button(
    id: impl Into<ElementId>,
    kind: InlineIcon,
    icon_size: f32,
    variant: ButtonVariant,
    message: Message,
    theme: AppTheme,
    cx: &mut Context<MinysweeperView>,
) -> AnyElement {
    let (bg, hover_bg, active_bg, fg, border) = button_palette(variant, true, theme);
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .p(px(5.0))
        .rounded(px(6.0))
        .border_1()
        .border_color(border)
        .bg(bg)
        .cursor_pointer()
        .flex_shrink_0()
        .hover(move |style| style.bg(hover_bg))
        .active(move |style| style.bg(active_bg))
        .on_click(cx.listener(move |this, _, _, cx| {
            this.dispatch(message.clone(), cx);
        }))
        .child(inline_icon(kind, icon_size, fg, theme))
        .into_any_element()
}

/// Interactive checkbox with crisp SVG checkmark and clickable text label
#[cfg(any(feature = "pattern", feature = "solver"))]
pub(crate) fn checkbox_control(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    checked: bool,
    message: Message,
    theme: AppTheme,
    cx: &mut Context<MinysweeperView>,
) -> AnyElement {
    let box_bg = if checked { theme.primary } else { theme.surface };
    let box_border = if checked { theme.primary } else { theme.border };
    let check_color = theme.text_on(theme.primary);

    let indicator = div()
        .size(px(16.0))
        .rounded(px(4.0))
        .border_1()
        .border_color(box_border)
        .bg(box_bg)
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .when(checked, |el| el.child(checkmark_icon(11.0, check_color)));

    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(5.0))
        .cursor_pointer()
        .flex_shrink_0()
        .on_click(cx.listener(move |this, _, _, cx| {
            this.dispatch(message.clone(), cx);
        }))
        .child(indicator)
        .child(div().text_size(px(12.0)).text_color(theme.text).child(label.into()))
        .into_any_element()
}

/// Interactive self-contained horizontal slider supporting click-to-jump and smooth dragging
#[allow(clippy::too_many_arguments, reason = "compact reusable GPUI slider constructor")]
pub(crate) fn slider_control(
    id: impl Into<ElementId>,
    value: u16,
    min: u16,
    max: u16,
    track_width: SliderWidth,
    touch_friendly: bool,
    theme: AppTheme,
    view: Entity<MinysweeperView>,
    to_message: fn(u16) -> Message,
) -> AnyElement {
    SliderElement {
        id: id.into(),
        value,
        min,
        max,
        track_width,
        touch_friendly,
        theme,
        view,
        to_message,
    }
    .into_any_element()
}

struct SliderElement {
    id: ElementId,
    value: u16,
    min: u16,
    max: u16,
    track_width: SliderWidth,
    touch_friendly: bool,
    theme: AppTheme,
    view: Entity<MinysweeperView>,
    to_message: fn(u16) -> Message,
}

impl Element for SliderElement {
    type RequestLayoutState = ();
    type PrepaintState = (Hitbox, Rc<Cell<bool>>);

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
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
        match self.track_width {
            SliderWidth::Fixed(width) => {
                style.size.width = px(width).into();
                style.flex_shrink = 0.0;
            }
            SliderWidth::Fill => {
                style.size.width = relative(1.0).into();
                style.min_size.width = px(48.0).into();
                style.flex_grow = 1.0;
                style.flex_shrink = 1.0;
            }
        }
        style.size.height = px(if self.touch_friendly { 30.0 } else { 22.0 }).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        _cx: &mut App,
    ) -> Self::PrepaintState {
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        let dragging = match id {
            Some(global_id) => window.with_element_state(global_id, |state: Option<Rc<Cell<bool>>>, _| {
                let flag = state.unwrap_or_default();
                (Rc::clone(&flag), flag)
            }),
            None => Rc::new(Cell::new(false)),
        };
        (hitbox, dragging)
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        _cx: &mut App,
    ) {
        let (hitbox, dragging) = prepaint.clone();
        window.set_cursor_style(CursorStyle::PointingHand, &hitbox);

        let ratio = if self.max <= self.min {
            0.0
        } else {
            f32::from(self.value.saturating_sub(self.min)) / f32::from(self.max - self.min)
        }
        .clamp(0.0, 1.0);

        let track_h = px(if self.touch_friendly { 7.0 } else { 6.0 });
        let thumb_d = px(if self.touch_friendly { 18.0 } else { 14.0 });
        let center_y = bounds.origin.y + bounds.size.height * 0.5;
        let track_y = center_y - track_h * 0.5;
        let fill_w = px(f32::from(bounds.size.width) * ratio);

        window.paint_quad(quad(
            Bounds::new(point(bounds.origin.x, track_y), size(bounds.size.width, track_h)),
            Corners::all(px(3.5)),
            self.theme.tile,
            Edges::all(px(0.0)),
            gpui::transparent_black(),
            BorderStyle::Solid,
        ));

        if f32::from(fill_w) > 0.5 {
            window.paint_quad(quad(
                Bounds::new(point(bounds.origin.x, track_y), size(fill_w, track_h)),
                Corners::all(px(3.5)),
                self.theme.primary,
                Edges::all(px(0.0)),
                gpui::transparent_black(),
                BorderStyle::Solid,
            ));
        }

        let max_thumb_travel = (f32::from(bounds.size.width) - f32::from(thumb_d)).max(0.0);
        let thumb_x = bounds.origin.x + px(max_thumb_travel * ratio);
        let thumb_y = center_y - thumb_d * 0.5;
        let thumb_radius = thumb_d * 0.5;
        window.paint_quad(quad(
            Bounds::new(point(thumb_x, thumb_y), size(thumb_d, thumb_d)),
            Corners::all(thumb_radius),
            self.theme.panel,
            Edges::all(px(2.0)),
            self.theme.strong_tint(self.theme.primary),
            BorderStyle::Solid,
        ));

        let min = self.min;
        let max = self.max;
        let to_message = self.to_message;

        let down_dragging = Rc::clone(&dragging);
        let down_view = self.view.clone();
        let down_hitbox = hitbox;
        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble || event.button != MouseButton::Left || !down_hitbox.is_hovered(window) {
                return;
            }
            down_dragging.set(true);
            let next = slider_value_at(bounds, min, max, event.position.x);
            down_view.update(cx, |this, cx| this.dispatch(to_message(next), cx));
        });

        let move_dragging = Rc::clone(&dragging);
        let move_view = self.view.clone();
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, _window, cx| {
            if phase != DispatchPhase::Bubble || !move_dragging.get() {
                return;
            }
            if event.pressed_button != Some(MouseButton::Left) {
                move_dragging.set(false);
                return;
            }
            let next = slider_value_at(bounds, min, max, event.position.x);
            move_view.update(cx, |this, cx| this.dispatch(to_message(next), cx));
        });

        window.on_mouse_event(move |event: &MouseUpEvent, phase, _window, _cx| {
            if phase == DispatchPhase::Bubble && event.button == MouseButton::Left {
                dragging.set(false);
            }
        });
    }
}

fn slider_value_at(bounds: Bounds<Pixels>, min: u16, max: u16, pointer_x: Pixels) -> u16 {
    let width = f32::from(bounds.size.width);
    if width <= 1.0 || max <= min {
        return min;
    }
    let ratio = ((f32::from(pointer_x) - f32::from(bounds.origin.x)) / width).clamp(0.0, 1.0);
    let span = f32::from(max - min);
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "ratio is clamped to 0.0..=1.0 and span fits in u16"
    )]
    let offset = (ratio * span).round() as u16;
    min.saturating_add(offset).min(max)
}

fn button_palette(variant: ButtonVariant, enabled: bool, theme: AppTheme) -> (Hsla, Hsla, Hsla, Hsla, Hsla) {
    if !enabled {
        return (theme.recessed, theme.recessed, theme.recessed, theme.muted, theme.tile);
    }

    match variant {
        ButtonVariant::Primary => {
            let fg = theme.text_on(theme.primary);
            let strong = theme.strong_tint(theme.primary);
            (theme.primary, mix_hsla(theme.primary, fg, 0.12), strong, fg, strong)
        }
        ButtonVariant::Secondary => (
            theme.tile,
            theme.tile_hover,
            theme.border,
            theme.text_on(theme.tile),
            theme.border,
        ),
        #[cfg(feature = "pattern")]
        ButtonVariant::Danger => {
            let fg = theme.text_on(theme.danger);
            let strong = theme.strong_tint(theme.danger);
            (theme.danger, mix_hsla(theme.danger, fg, 0.14), strong, fg, strong)
        }
    }
}
