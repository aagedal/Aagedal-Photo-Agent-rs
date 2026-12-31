//! The "People Library" menu (SwiftUI `KnownPeopleInterchangeMenu`, shown in Settings › Known
//! People and in the Known People window) and the operations behind it. Formats live in
//! [`crate::known_people_package`].
//!
//! - Import People Library… — a `.aagedalpeople` package or `.aagedalpeople.zip`; replaces the
//!   whole local library after a confirmation that compares library ids and counts.
//! - Export People Library… › Directory Package… / ZIP Archive…
//! - Legacy ZIP › Import Legacy ZIP (Additive)… / Export Legacy ZIP… (the earlier Rust
//!   `.apa-people.json` archive is still accepted by the legacy import).
//!
//! People Library import and export need local storage, like SwiftUI: with Known People iCloud
//! sync on, the menu explains why they're unavailable.

use crate::app::PhotoApp;
use crate::app_paths::SharedLibrary;
use crate::known_people_package::{self as package, PackageFormat};
use crate::ui::theme::{
    ACCENT_BLUE, SETTINGS_BG_CARD as BG_CARD, SETTINGS_BG_CARD_HOVER as BG_CARD_HOVER,
    SETTINGS_BORDER_HAIRLINE as BORDER_HAIRLINE, SETTINGS_TEXT_MUTED as TEXT_MUTED,
    SETTINGS_TEXT_PRIMARY as TEXT_PRIMARY,
};
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, Context, ElementId, Entity, InteractiveElement, IntoElement, ParentElement, PathPromptOptions,
    PromptButton, PromptLevel, SharedString, StatefulInteractiveElement, Styled, Window, div, px, rgb,
};
use std::path::{Path, PathBuf};

/// One entry of the People Library menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PeopleLibraryAction {
    Import,
    Export(PackageFormat),
    ImportLegacy,
    ExportLegacy,
}

/// The view that hosts the menu: where its open flag, app and banner live.
pub(crate) trait PeopleLibraryHost: 'static + Sized {
    fn people_library_menu_open(&mut self) -> &mut bool;
    fn people_library_app(&self) -> Entity<PhotoApp>;
    fn people_library_banner(&mut self, ok: bool, message: String);
}

impl PhotoApp {
    fn known_people_root() -> PathBuf {
        SharedLibrary::KnownPeople.dir()
    }

    /// Replace the library with an admitted package (after the user confirmed).
    fn replace_known_people_library(&mut self, admitted: package::AdmittedPackage) -> anyhow::Result<usize> {
        if let Some(reason) = self.known_people.read_only_reason() {
            anyhow::bail!("{reason}");
        }
        package::replace_library(&mut self.known_people, &Self::known_people_root(), admitted)
    }

    fn import_legacy_known_people(&mut self, path: &Path) -> anyhow::Result<usize> {
        if let Some(reason) = self.known_people.read_only_reason() {
            anyhow::bail!("{reason}");
        }
        package::import_legacy_file(&mut self.known_people, path)
    }
}

/// `destination` with the format's required suffix (SwiftUI's panels only allow those).
fn with_suffix(path: PathBuf, action: PeopleLibraryAction) -> PathBuf {
    let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let fixed = match action {
        PeopleLibraryAction::Export(PackageFormat::Zip) if !name.ends_with(package::ZIP_SUFFIX) => {
            let stem = name.strip_suffix(".zip").unwrap_or(&name).trim_end_matches(".aagedalpeople");
            format!("{stem}{}", package::ZIP_SUFFIX)
        }
        PeopleLibraryAction::Export(PackageFormat::Directory) if !name.ends_with(".aagedalpeople") => {
            format!("{name}.aagedalpeople")
        }
        PeopleLibraryAction::ExportLegacy if !name.to_lowercase().ends_with(".zip") => format!("{name}.zip"),
        _ => return path,
    };
    path.with_file_name(fixed)
}

fn default_name(action: PeopleLibraryAction) -> &'static str {
    match action {
        PeopleLibraryAction::Export(PackageFormat::Zip) => package::DEFAULT_ZIP_NAME,
        PeopleLibraryAction::Export(PackageFormat::Directory) => package::DEFAULT_PACKAGE_NAME,
        _ => package::DEFAULT_LEGACY_NAME,
    }
}

/// Run a menu action: pick the file, do the work off the main thread, confirm a replacement.
pub(crate) fn run_people_library_action<V: PeopleLibraryHost>(
    host: &mut V,
    action: PeopleLibraryAction,
    window: &mut Window,
    cx: &mut Context<V>,
) {
    let library_action = matches!(action, PeopleLibraryAction::Import | PeopleLibraryAction::Export(_));
    if library_action && let Some(reason) = package::unavailable_reason() {
        host.people_library_banner(false, reason.to_string());
        cx.notify();
        return;
    }
    let dir = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
    match action {
        PeopleLibraryAction::Import | PeopleLibraryAction::ImportLegacy => {
            let rx = cx.prompt_for_paths(PathPromptOptions {
                files: true,
                // A `.aagedalpeople` package is a folder outside macOS.
                directories: action == PeopleLibraryAction::Import,
                multiple: false,
                prompt: Some(if action == PeopleLibraryAction::Import { tr!("Import People Library") } else { tr!("Import Legacy Known People ZIP") }.into()),
            });
            cx.spawn_in(window, async move |this, cx| {
                let Ok(Ok(Some(paths))) = rx.await else { return };
                let Some(path) = paths.into_iter().next() else { return };
                if action == PeopleLibraryAction::ImportLegacy {
                    let _ = this.update(cx, |v, cx| {
                        let app = v.people_library_app();
                        let result = app.update(cx, |app, cx| {
                            let r = app.import_legacy_known_people(&path);
                            cx.notify();
                            r
                        });
                        match result {
                            Ok(n) => v.people_library_banner(true, tr!("Legacy ZIP added %lld people", n)),
                            Err(e) => v.people_library_banner(false, tr!("Legacy import failed: %@", e)),
                        }
                        cx.notify();
                    });
                    return;
                }
                let read = cx.background_executor().spawn(async move { package::read_package(&path) }).await;
                let admitted = match read {
                    Ok(a) => a,
                    Err(e) => {
                        let _ = this.update(cx, |v, cx| {
                            v.people_library_banner(false, tr!("Known People interchange did not finish: %@", e));
                            cx.notify();
                        });
                        return;
                    }
                };
                let Ok(answer) = this.update_in(cx, |v, window, cx| {
                    let app = v.people_library_app();
                    let kp = &app.read(cx).known_people;
                    let current_id = package::current_library_id(&PhotoApp::known_people_root());
                    let samples = kp.people.iter().map(|p| p.embeddings.len()).sum();
                    let (title, message) = package::import_prompt(&admitted, current_id, kp.people.len(), samples);
                    window.prompt(
                        PromptLevel::Warning,
                        &title,
                        Some(&message),
                        &[PromptButton::new(tr!("Replace Library")), PromptButton::cancel(tr!("Cancel"))],
                        cx,
                    )
                }) else {
                    return;
                };
                if answer.await.ok() != Some(0) {
                    return;
                }
                let _ = this.update(cx, |v, cx| {
                    let app = v.people_library_app();
                    let result = app.update(cx, |app, cx| {
                        let r = app.replace_known_people_library(admitted);
                        cx.notify();
                        r
                    });
                    match result {
                        Ok(_) => v.people_library_banner(true, tr!("Known People library replaced").into()),
                        Err(e) => v.people_library_banner(false, tr!("Known People interchange did not finish: %@", e)),
                    }
                    cx.notify();
                });
            })
            .detach();
        }
        PeopleLibraryAction::Export(_) | PeopleLibraryAction::ExportLegacy => {
            let rx = cx.prompt_for_new_path(&dir, Some(default_name(action)));
            cx.spawn_in(window, async move |this, cx| {
                let Ok(Ok(Some(path))) = rx.await else { return };
                let path = with_suffix(path, action);
                let Ok(db) = this.update(cx, |v, cx| v.people_library_app().read(cx).known_people.clone()) else {
                    return;
                };
                let root = PhotoApp::known_people_root();
                let result = cx
                    .background_executor()
                    .spawn(async move {
                        match action {
                            PeopleLibraryAction::Export(format) => package::export_library(&db, &root, &path, format),
                            _ => package::export_legacy_zip(&db).and_then(|bytes| package::write_file_atomically(&path, &bytes)),
                        }
                    })
                    .await;
                let _ = this.update(cx, |v, cx| {
                    let legacy = action == PeopleLibraryAction::ExportLegacy;
                    match (result, legacy) {
                        (Ok(()), false) => v.people_library_banner(true, tr!("Known People package exported").into()),
                        (Ok(()), true) => v.people_library_banner(true, tr!("Legacy ZIP export complete").into()),
                        (Err(e), false) => v.people_library_banner(false, tr!("Known People interchange did not finish: %@", e)),
                        (Err(e), true) => v.people_library_banner(false, tr!("Legacy export failed: %@", e)),
                    }
                    cx.notify();
                });
            })
            .detach();
        }
    }
}

/// The "People Library" button and its menu, in SwiftUI's order and wording.
pub(crate) fn render_people_library_menu<V: PeopleLibraryHost>(
    id_prefix: &'static str,
    open: bool,
    cx: &mut Context<V>,
) -> AnyElement {
    let unavailable = package::unavailable_reason();
    let available = unavailable.is_none();
    let item = |id: &str, label: &'static str, indent: bool, enabled: bool, action: PeopleLibraryAction, cx: &mut Context<V>| {
        div()
            .id(ElementId::Name(SharedString::from(format!("{id_prefix}-{id}"))))
            .px_2()
            .py_1()
            .when(indent, |d| d.pl_5())
            .rounded_sm()
            .text_xs()
            .text_color(if enabled { rgb(TEXT_PRIMARY) } else { rgb(TEXT_MUTED) })
            .when(enabled, |d| {
                d.cursor_pointer().hover(|s| s.bg(rgb(ACCENT_BLUE))).on_click(cx.listener(move |v: &mut V, _, window, cx| {
                    *v.people_library_menu_open() = false;
                    run_people_library_action(v, action, window, cx);
                    cx.notify();
                }))
            })
            .child(label)
    };
    let header = |label: &'static str| div().px_2().pt_1().text_xs().text_color(rgb(TEXT_MUTED)).child(label);
    let note = |text: &'static str| div().px_2().py_1().text_size(px(10.5)).text_color(rgb(TEXT_MUTED)).child(text);
    let separator = || div().my_1().h(px(1.0)).bg(rgb(0x35353f));
    div()
        .relative()
        .child(
            div()
                .id(ElementId::Name(SharedString::from(format!("{id_prefix}-button"))))
                .px_2p5()
                .py_1()
                .rounded_md()
                .bg(rgb(BG_CARD))
                .border_1()
                .border_color(rgb(BORDER_HAIRLINE))
                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                .cursor_pointer()
                .text_xs()
                .text_color(rgb(TEXT_PRIMARY))
                .tooltip(|_, cx| {
                    use gpui::AppContext as _;
                    cx.new(|_| Tip(tr!("Import, replace, or export the Known People library"))).into()
                })
                .on_click(cx.listener(|v: &mut V, _, _, cx| {
                    let flag = v.people_library_menu_open();
                    *flag = !*flag;
                    cx.notify();
                }))
                .child(format!("{} ▾", tr!("People Library"))),
        )
        .when(open, |d| {
            d.child(
                div()
                    .absolute()
                    .top(px(28.0))
                    .left_0()
                    .w(px(280.0))
                    .p_1()
                    .rounded_md()
                    .bg(rgb(0x232329))
                    .border_1()
                    .border_color(rgb(0x3a3a44))
                    .shadow_lg()
                    .flex()
                    .flex_col()
                    .gap(px(1.0))
                    .child(item("import", tr!("Import People Library…"), false, available, PeopleLibraryAction::Import, cx))
                    .child(header(tr!("Export People Library…")))
                    .child(item("export-dir", tr!("Directory Package…"), true, available, PeopleLibraryAction::Export(PackageFormat::Directory), cx))
                    .child(item("export-zip", tr!("ZIP Archive…"), true, available, PeopleLibraryAction::Export(PackageFormat::Zip), cx))
                    .when_some(unavailable, |d, reason| d.child(separator()).child(note(reason)))
                    .child(separator())
                    .child(header(tr!("Legacy ZIP")))
                    .child(item("import-legacy", tr!("Import Legacy ZIP (Additive)…"), true, true, PeopleLibraryAction::ImportLegacy, cx))
                    .child(item("export-legacy", tr!("Export Legacy ZIP…"), true, true, PeopleLibraryAction::ExportLegacy, cx))
                    .child(note(tr!("Legacy ZIP import only adds unseen UUIDs. It does not restore renames or removals."))),
            )
        })
        .into_any_element()
}

/// A plain text tooltip.
pub(crate) struct Tip(pub &'static str);

impl gpui::Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py_1()
            .rounded_md()
            .bg(rgb(0x2a2a30))
            .border_1()
            .border_color(rgb(BORDER_HAIRLINE))
            .text_xs()
            .text_color(rgb(TEXT_PRIMARY))
            .child(self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn export_destinations_get_the_formats_suffix() {
        let zip = PeopleLibraryAction::Export(PackageFormat::Zip);
        let dir = PeopleLibraryAction::Export(PackageFormat::Directory);
        assert_eq!(with_suffix("/t/People.zip".into(), zip), PathBuf::from("/t/People.aagedalpeople.zip"));
        assert_eq!(with_suffix("/t/People".into(), zip), PathBuf::from("/t/People.aagedalpeople.zip"));
        assert_eq!(with_suffix("/t/P.aagedalpeople.zip".into(), zip), PathBuf::from("/t/P.aagedalpeople.zip"));
        assert_eq!(with_suffix("/t/People".into(), dir), PathBuf::from("/t/People.aagedalpeople"));
        assert_eq!(with_suffix("/t/Old".into(), PeopleLibraryAction::ExportLegacy), PathBuf::from("/t/Old.zip"));
    }
}
