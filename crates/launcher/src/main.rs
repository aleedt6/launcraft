mod app;
mod prefs;
mod styles;
mod view;
mod worker;

use app::Launcher;

fn main() -> iced::Result {
    iced::application(Launcher::new, Launcher::update, view::view)
        .title("Launcraft")
        .window_size((960.0, 600.0))
        .theme(|_: &Launcher| iced::Theme::Dark)
        .subscription(Launcher::subscription)
        .centered()
        .run()
}
