//! Opens the Keyboard Shortcuts window (SwiftUI `KeyboardShortcutEditorWindow`, ⌥⌘K): one
//! instance, 1060 × 840, brought to the front when already open.

use super::*;
use crate::settings_window::SettingsWindow;

impl PhotoApp {
    pub(crate) fn open_keyboard_shortcuts_window(&mut self, cx: &mut Context<Self>) {
        if let Some(handle) = self.structure.shortcuts_window {
            if handle.update(cx, |_, window, _| window.activate_window()).is_ok() {
                return;
            }
            self.structure.shortcuts_window = None;
        }
        let app_entity = cx.entity();
        let bounds = Bounds::centered(None, size(px(1060.0), px(840.0)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some(tr!("Keyboard Shortcuts").into()),
                appears_transparent: true,
                traffic_light_position: Some(point(px(14.0), px(14.0))),
            }),
            app_owns_titlebar_drag: true,
            window_min_size: Some(size(px(760.0), px(520.0))),
            ..Default::default()
        };
        let open = cx.open_window(options, move |window, cx| {
            window.set_window_title(tr!("Keyboard Shortcuts"));
            cx.new(|cx| {
                SettingsWindow::new(app_entity, SettingsTab::Shortcuts, None, None, window, cx)
                    .as_shortcuts_window()
            })
        });
        cx.spawn(async move |this, cx| match open.await {
            Ok(handle) => {
                let _ = this.update(cx, |app, _| app.structure.shortcuts_window = Some(handle));
            }
            Err(err) => eprintln!("[keyboard-shortcuts] could not open the window: {err:#}"),
        })
        .detach();
    }
}
