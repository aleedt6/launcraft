use iced::widget::{column, container};
use iced::{Color, Element, Fill, Theme};

fn main() -> iced::Result {
    iced::application(Launcraft::new, Launcraft::update, Launcraft::view)
        .title("Launcraft")
        .window_size((960.0, 600.0))
        .theme(|_: &Launcraft| Theme::Dark)
        .centered()
        .run()
}

#[derive(Debug, Default)]
struct Launcraft;

#[derive(Debug, Clone)]
enum Message {}

impl Launcraft {
    fn new() -> Self {
        Self
    }

    #[expect(
        clippy::needless_pass_by_value,
        reason = "iced delivers messages to update by value"
    )]
    fn update(_state: &mut Self, message: Message) {
        match message {}
    }

    fn view(_state: &Self) -> Element<'_, Message> {
        container(column![])
            .width(Fill)
            .height(Fill)
            .style(|_theme: &Theme| container::Style {
                background: Some(Color::BLACK.into()),
                ..container::Style::default()
            })
            .into()
    }
}
