//! Native and WebAssembly GUI entrypoint for Minysweeper

use iced::widget::{button, center, column, text};
use iced::{Alignment, Element, Fill};

fn main() -> Result<(), String> {
    init_logging();

    iced::application(Minysweeper::default, Minysweeper::update, Minysweeper::view)
        .title("Minysweeper")
        .centered()
        .run()
        .map_err(|error| format!("Failed to run Minysweeper GUI - {error}"))
}

fn init_logging() {
    #[cfg(target_arch = "wasm32")]
    {
        console_log::init().expect("Failed to initialize browser console logger");
        std::panic::set_hook(Box::new(console_error_panic_hook::hook));
    }

    #[cfg(not(target_arch = "wasm32"))]
    tracing_subscriber::fmt::init();
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Minysweeper {
    clicks: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Message {
    Increment,
}

impl Minysweeper {
    fn update(&mut self, message: Message) {
        match message {
            Message::Increment => {
                self.clicks = self.clicks.saturating_add(1);
            }
        }
    }

    fn view(&self) -> Element<'_, Message> {
        let content = column![
            text("Hello, Minysweeper!").size(32),
            text(format!("Clicks: {}", self.clicks)),
            button("Click me").on_press(Message::Increment),
        ]
        .spacing(12)
        .align_x(Alignment::Center);

        center(content).width(Fill).height(Fill).into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_increment_updates_clicks() {
        let mut app = Minysweeper::default();
        assert_eq!(app.clicks, 0);

        app.update(Message::Increment);
        assert_eq!(app.clicks, 1);
    }
}
