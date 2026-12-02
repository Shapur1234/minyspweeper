//! Native and WebAssembly GPUI entry point for Minysweeper

#![cfg_attr(all(target_os = "windows", not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod engine;
#[cfg(feature = "pattern")]
mod patterns;
mod setup;
mod theme;
mod view;

#[cfg(target_arch = "wasm32")]
use std::borrow::Cow;

use gpui::{App, Bounds, QuitMode, TitlebarOptions, WindowBounds, WindowOptions, prelude::*, px, size};

use crate::view::{MinysweeperView, bind_shortcuts};

#[cfg(target_arch = "wasm32")]
const LIBERATION_SANS_REGULAR: &[u8] = include_bytes!("../assets/fonts/LiberationSans-Regular.ttf");
#[cfg(target_arch = "wasm32")]
const LIBERATION_SANS_BOLD: &[u8] = include_bytes!("../assets/fonts/LiberationSans-Bold.ttf");

fn main() {
    init_runtime();

    gpui_platform::application()
        .with_quit_mode(QuitMode::LastWindowClosed)
        .run(|cx: &mut App| {
            register_bundled_fonts(cx);
            bind_shortcuts(cx);

            let bounds = Bounds::centered(None, size(px(1120.0), px(760.0)), cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(680.0), px(480.0))),
                titlebar: Some(TitlebarOptions {
                    title: Some("Minysweeper".into()),
                    ..TitlebarOptions::default()
                }),
                app_id: Some(String::from("minysweeper")),
                ..WindowOptions::default()
            };

            cx.open_window(options, |window, cx| cx.new(|cx| MinysweeperView::new(window, cx)))
                .detach_and_log_err(cx);
            cx.activate(true);
        });
}

fn init_runtime() {
    #[cfg(target_arch = "wasm32")]
    gpui_platform::web_init();

    #[cfg(not(target_arch = "wasm32"))]
    tracing_subscriber::fmt::init();
}

#[cfg(target_arch = "wasm32")]
fn register_bundled_fonts(cx: &App) {
    let fonts = vec![
        Cow::Borrowed(LIBERATION_SANS_REGULAR),
        Cow::Borrowed(LIBERATION_SANS_BOLD),
    ];
    cx.text_system()
        .add_fonts(fonts)
        .expect("Failed to register bundled Liberation Sans fonts");
}

#[cfg(not(target_arch = "wasm32"))]
fn register_bundled_fonts(_cx: &App) {}
