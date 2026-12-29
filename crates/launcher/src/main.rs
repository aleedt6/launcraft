mod app;
mod avatar;
mod icons;
mod motion;
mod prefs;
mod primary;
mod profile;
mod profile_view;
mod scene;
mod skin3d;
mod styles;
mod view;
mod worker;

use app::Launcher;
use iced::Size;
use iced::font::Weight;
use iced::window;

fn main() -> iced::Result {
    let mut application = iced::application(Launcher::new, Launcher::update, view::view)
        .title("Launcraft")
        .window(window::Settings {
            size: Size::new(960.0, 640.0),
            min_size: Some(Size::new(900.0, 560.0)),
            decorations: false,
            resizable: true,
            ..window::Settings::default()
        })
        .default_font(styles::sans(Weight::Normal))
        .theme(|_: &Launcher| iced::Theme::Dark)
        .subscription(Launcher::subscription)
        .centered();
    for font in styles::FONT_BYTES {
        application = application.font(font);
    }
    application.run()
}
