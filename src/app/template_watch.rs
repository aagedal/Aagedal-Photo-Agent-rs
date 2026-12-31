//! Live reload of the metadata and Develop template libraries when their folders change on
//! disk (SwiftUI, iCloud sync or another Rust instance wrote them).
//!
//! SwiftUI has no watcher of its own: `TemplateViewModel` and `DevelopTemplateViewModel` call
//! `loadTemplates()` when the template palettes open (`ContentView` overlays), when Settings
//! appears, and on `.templatesStorageDidChange` (Templates iCloud sync turned on or off). Rust
//! does the same when its palette opens and, since another app can write the shared folders at
//! any time, also polls a cheap folder fingerprint every second (like `receipts.json` in
//! `deadline_workspace.rs`).
//!
//! - **No clobbering:** while the Settings template editor holds typing that isn't saved yet,
//!   the metadata reload waits. (Rust saves every other template change at once, and the
//!   library's `save` only writes templates Rust changed, so nothing else can be lost.)
//! - **No loops:** reloading never writes. After Rust's own save the fingerprint changes, the
//!   reload reads back what Rust already holds, and nothing is replaced or redrawn.

use super::*;
use crate::list_watcher::LIST_WATCH_INTERVAL;

type Stamp = Vec<(String, u64, Option<std::time::SystemTime>)>;

fn metadata_stamp() -> Stamp {
    crate::swift_templates::metadata_library().change_stamp()
}

fn develop_stamp() -> Stamp {
    crate::swift_templates::develop_library().change_stamp()
}

/// What a metadata reload did.
enum MetadataReload {
    Unchanged,
    /// The Settings editor has unsaved typing; try again later.
    Deferred,
    /// The list changed; the Settings window (if open) must re-show the selected template.
    Replaced {
        settings: Option<WindowHandle<SettingsWindow>>,
        selected_id: Option<String>,
    },
}

/// Whether two template lists are the same, field for field.
fn same_list<T: serde::Serialize>(a: &[T], b: &[T]) -> bool {
    serde_json::to_value(a).ok() == serde_json::to_value(b).ok()
}

impl PhotoApp {
    pub(crate) fn start_template_watcher(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let stamps = cx
                .background_executor()
                .spawn(async { (metadata_stamp(), develop_stamp()) })
                .await;
            let (mut metadata, mut develop) = stamps;
            loop {
                cx.background_executor().timer(LIST_WATCH_INTERVAL).await;
                let (metadata_now, develop_now) = cx
                    .background_executor()
                    .spawn(async { (metadata_stamp(), develop_stamp()) })
                    .await;
                if develop_now != develop {
                    develop = develop_now;
                    if this.update(cx, |app, cx| app.reload_develop_templates(cx)).is_err() {
                        break;
                    }
                }
                if metadata_now != metadata {
                    let Ok(outcome) = this.update(cx, |app, cx| app.reload_metadata_templates(cx))
                    else {
                        break;
                    };
                    match outcome {
                        // Keep the old fingerprint so the next tick tries again.
                        MetadataReload::Deferred => continue,
                        MetadataReload::Unchanged => {}
                        MetadataReload::Replaced { settings, selected_id } => {
                            if let Some(handle) = settings {
                                let _ = handle.update(cx, |win, _, cx| {
                                    win.templates_reloaded(selected_id, cx);
                                });
                            }
                        }
                    }
                    metadata = metadata_now;
                }
            }
        })
        .detach();
    }

    /// SwiftUI reloads both libraries when a template palette opens.
    pub(super) fn reload_templates_now(&mut self, cx: &mut Context<Self>) {
        self.reload_develop_templates(cx);
        if let MetadataReload::Replaced { settings: Some(handle), selected_id } =
            self.reload_metadata_templates(cx)
        {
            // The Settings window reads the app while it updates, so do it after this update.
            cx.defer(move |cx| {
                let _ = handle.update(cx, |win, _, cx| win.templates_reloaded(selected_id, cx));
            });
        }
    }

    fn reload_metadata_templates(&mut self, cx: &mut Context<Self>) -> MetadataReload {
        let settings = self.settings_window;
        let editor = settings.and_then(|handle| {
            let win = handle.read(cx).ok()?;
            Some((
                win.template_editor_has_unsaved_edits(&self.templates),
                win.selected_template_id(&self.templates),
            ))
        });
        let (dirty, selected_id) = editor.unwrap_or((false, None));
        if dirty {
            return MetadataReload::Deferred;
        }
        let loaded = load_templates();
        if same_list(&loaded, &self.templates) {
            return MetadataReload::Unchanged;
        }
        self.templates = loaded;
        cx.notify();
        MetadataReload::Replaced { settings, selected_id }
    }

    fn reload_develop_templates(&mut self, cx: &mut Context<Self>) {
        let loaded = load_develop_templates();
        if same_list(&loaded, &self.develop_templates) {
            return;
        }
        self.develop_templates = loaded;
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::swift_templates::{Library, MetadataKind};

    #[test]
    fn the_folder_fingerprint_changes_for_outside_writes_but_not_for_reads() {
        let tmp = std::env::temp_dir().join(format!("template-watch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let dir = tmp.join("Templates");
        let state = tmp.join("state");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::create_dir_all(&state).unwrap();
        let library: Library<MetadataKind> =
            Library::new(dir.clone(), state.clone(), state.join("templates.json"), true);

        let empty = library.change_stamp();
        let template = MetadataTemplate {
            id: "6F9619FF-8B86-D011-B42D-00C04FC964FF".into(),
            name: "Desk".into(),
            ..Default::default()
        };
        library.save(std::slice::from_ref(&template)).unwrap();
        let saved = library.change_stamp();
        assert_ne!(saved, empty, "a new template file changes it");

        assert_eq!(library.load().len(), 1);
        assert_eq!(library.change_stamp(), saved, "loading writes nothing");
        library.save(std::slice::from_ref(&template)).unwrap();
        assert_eq!(library.change_stamp(), saved, "saving an unchanged list writes nothing");

        // Another app (here a second library on the same folder) adds a template.
        let other: Library<MetadataKind> =
            Library::new(dir.clone(), tmp.join("other"), tmp.join("other/templates.json"), true);
        let theirs = MetadataTemplate {
            id: "1B4E28BA-2FA1-11D2-883F-0016D3CCA427".into(),
            name: "From SwiftUI".into(),
            ..Default::default()
        };
        other.save(&[theirs]).unwrap();
        assert_ne!(library.change_stamp(), saved);
        let names: Vec<String> = library.load().into_iter().map(|t| t.name).collect();
        assert!(names.contains(&"From SwiftUI".to_string()), "{names:?}");

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn same_list_compares_every_field() {
        let a = MetadataTemplate { id: "a".into(), name: "A".into(), ..Default::default() };
        let mut b = a.clone();
        assert!(same_list(std::slice::from_ref(&a), std::slice::from_ref(&b)));
        b.headline = "changed".into();
        assert!(!same_list(&[a], &[b]));
    }
}
