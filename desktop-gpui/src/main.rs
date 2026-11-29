#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod assets;
mod components;
mod kernel;
mod theme;
mod views;

use app::QuickAgentApp;
use assets::CombinedAssets;
use gpui::{
    App, AppContext as _, Application, Bounds, TitlebarOptions, WindowBounds, WindowOptions, px,
    size,
};
use gpui_component::{Root, Theme, ThemeMode};
use theme::QuickPalette;

fn main() {
    let app = Application::new().with_assets(CombinedAssets);
    app.run(move |cx: &mut App| {
        gpui_component::init(cx);
        Theme::change(ThemeMode::Light, None, cx);
        let light = QuickPalette::light();
        Theme::global_mut(cx).colors.link = light.file_link;
        Theme::global_mut(cx).colors.link_hover = light.file_link;

        let bounds = Bounds::centered(None, size(px(1440.), px(900.)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some("QuickAgent · Native GPUI".into()),
                appears_transparent: false,
                ..Default::default()
            }),
            ..Default::default()
        };

        cx.open_window(options, |window, cx| {
            let view = cx.new(|cx| QuickAgentApp::new(window, cx));
            cx.new(|cx| Root::new(view, window, cx))
        })
        .expect("failed to open QuickAgent GPUI window");
    });
}
