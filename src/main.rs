mod app;
mod decoder;
mod edits;
mod export;
mod faces;
mod metadata;
mod rename;
mod shortcuts;
mod similarity;
mod templates;
mod trash;
mod ui;

use app::PhotoApp;
use gpui::{
    App, AppContext, Bounds, KeyBinding, Menu, MenuItem, WindowBounds, WindowOptions, actions, px,
    size,
};
use std::path::PathBuf;

actions!(aagedal_photo_agent, [Quit]);

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let initial_dir = match args.first().map(|s| s.as_str()) {
        Some("--demo") => decoder::ensure_demo_folder().ok(),
        Some(path_str) => {
            let p = PathBuf::from(path_str);
            if p.is_dir() {
                Some(p)
            } else if p.is_file() {
                p.parent().map(PathBuf::from)
            } else {
                eprintln!("Path not found: {path_str}");
                None
            }
        }
        None => None,
    };

    gpui_platform::application().run(move |cx: &mut App| {
        cx.on_action(|_: &Quit, cx| cx.quit());
        #[cfg(target_os = "macos")]
        cx.bind_keys([KeyBinding::new("cmd-q", Quit, None)]);
        #[cfg(not(target_os = "macos"))]
        cx.bind_keys([KeyBinding::new("ctrl-q", Quit, None)]);
        cx.set_menus(vec![Menu {
            name: "Aagedal Photo Agent".into(),
            items: vec![MenuItem::action("Quit Aagedal Photo Agent", Quit)],
            disabled: false,
        }]);
        cx.activate(true);

        let bounds = Bounds::centered(None, size(px(1480.0), px(920.0)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            ..Default::default()
        };

        cx.open_window(options, move |window, cx| {
            window.set_window_title("Aagedal Photo Agent");
            cx.new(|cx| PhotoApp::new(initial_dir, window, cx))
        })
        .detach();
    });
}
