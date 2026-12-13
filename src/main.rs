mod app;
mod decoder;
mod edits;
mod faces;
mod metadata;
mod shortcuts;
mod templates;
mod trash;
mod ui;

use app::PhotoApp;
use gpui::{App, AppContext, Bounds, WindowBounds, WindowOptions, px, size};
use std::path::PathBuf;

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
