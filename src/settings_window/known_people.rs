//! Settings › Known People, after SwiftUI's `knownPeopleTab` (8fce56c6): the auto-match
//! confidence, the database summary with Browse… (the Known People window, where people are
//! renamed, merged and deleted), Clear Database, and Data Management.
//!
//! The "People Library" menu imports and exports SwiftUI's interchange formats (see
//! `crate::app::people_library`). Rust keeps two folder actions of its own here, "Save N Folder
//! Named" and "Match Folder Now". "Keep reusable face crops" has no Rust counterpart yet.

use super::*;
use crate::app_paths::SharedLibrary;
use crate::known_people_match::defaults::{MIN_CONFIDENCE, MIN_CONFIDENCE_KEY};
use gpui::AnyElement;

/// SwiftUI's slider range and step for "Auto-match Min Confidence". A candidate must already be
/// closer than the match threshold (0.68), so every match scores above 0.32.
const MIN_CONFIDENCE_RANGE: (f64, f64) = (0.32, 0.65);
const MIN_CONFIDENCE_STEP: f64 = 0.01;

/// What the pane measured when it was shown.
#[derive(Default)]
pub(super) struct KnownPeoplePaneState {
    /// `None` until measured; `Some(None)` when the folder couldn't be measured completely.
    stored_bytes: Option<Option<u64>>,
    /// The "People Library" menu is open.
    people_library_menu_open: bool,
}

impl crate::app::people_library::PeopleLibraryHost for SettingsWindow {
    fn people_library_menu_open(&mut self) -> &mut bool {
        &mut self.known_people_pane.people_library_menu_open
    }
    fn people_library_app(&self) -> gpui::Entity<PhotoApp> {
        self.app.clone()
    }
    fn people_library_banner(&mut self, ok: bool, message: String) {
        self.known_people_pane.stored_bytes = None;
        self.set_banner(ok, message);
    }
}

/// The stored auto-match confidence, stepped by `steps` and kept on SwiftUI's slider grid.
fn stepped_confidence(current: f64, steps: i32) -> f64 {
    let (lo, hi) = MIN_CONFIDENCE_RANGE;
    let grid = ((current - lo) / MIN_CONFIDENCE_STEP).round() as i32 + steps;
    let value = ((lo + f64::from(grid) * MIN_CONFIDENCE_STEP) * 100.0).round() / 100.0;
    value.clamp(lo, hi)
}

/// Total size of the files under `dir`; `None` if any part couldn't be read.
fn directory_size(dir: &std::path::Path) -> Option<u64> {
    let mut total = 0u64;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(next) = stack.pop() {
        for entry in std::fs::read_dir(&next).ok()? {
            let entry = entry.ok()?;
            let meta = entry.metadata().ok()?;
            if meta.is_dir() {
                stack.push(entry.path());
            } else {
                total += meta.len();
            }
        }
    }
    Some(total)
}

/// `ByteCountFormatter` with `.file` style: decimal units, whole KB, one decimal for MB and
/// two from GB.
fn file_size_label(bytes: u64) -> String {
    const UNITS: [(&str, usize); 4] = [("KB", 0), ("MB", 1), ("GB", 2), ("TB", 2)];
    if bytes < 1000 {
        return format!("{bytes} bytes");
    }
    let mut value = bytes as f64 / 1000.0;
    let mut unit = 0;
    while value >= 999.5 && unit < UNITS.len() - 1 {
        value /= 1000.0;
        unit += 1;
    }
    let (name, decimals) = UNITS[unit];
    format!("{value:.decimals$} {name}")
}

impl SettingsWindow {
    /// Measures again the next time the pane renders.
    pub(super) fn known_people_pane_shown(&mut self) {
        self.known_people_pane.stored_bytes = None;
    }

    fn open_known_people_window_from_settings(&mut self, cx: &mut Context<Self>) {
        self.app.update(cx, |app, cx| app.open_known_people_window(cx));
    }

    fn set_known_people_min_confidence(&mut self, value: f64, cx: &mut Context<Self>) {
        let _ = crate::swift_defaults::shared().set_float(MIN_CONFIDENCE_KEY, value);
        cx.notify();
    }

    /// "Clear Database" after SwiftUI's confirmation.
    fn confirm_clear_known_people(&mut self, people: usize, window: &mut Window, cx: &mut Context<Self>) {
        let answer = window.prompt(
            gpui::PromptLevel::Warning,
            tr!("Clear Known People Database?"),
            Some(&tr!(
                "This will permanently delete all %lld known people and their reference images. This cannot be undone.",
                people
            )),
            &[gpui::PromptButton::new(tr!("Clear")), gpui::PromptButton::cancel(tr!("Cancel"))],
            cx,
        );
        cx.spawn(async move |this, cx| {
            if answer.await.ok() != Some(0) {
                return;
            }
            let _ = this.update(cx, |win, cx| {
                let saved = win.app.update(cx, |app, cx| {
                    app.known_people.purge_biometric_data(true);
                    let saved = app.save_known_people_logged();
                    cx.notify();
                    saved
                });
                win.known_people_pane.stored_bytes = None;
                if saved {
                    win.set_banner(true, tr!("Cleared the Known People database"));
                } else {
                    win.set_banner(false, tr!("The Known People database couldn’t be cleared"));
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn render_known_people_pane(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let (people, samples, named_in_folder) = {
            let app = self.app.read(cx);
            let people = app.known_people.people.len();
            let samples = app.known_people.people.iter().map(|p| p.embeddings.len()).sum::<usize>();
            let named = app
                .face_db
                .clusters
                .iter()
                .filter(|c| !c.ignored && c.name.is_some())
                .count();
            (people, samples, named)
        };
        let sync_enabled = SharedLibrary::KnownPeople.icloud_enabled();
        if self.known_people_pane.stored_bytes.is_none() {
            self.known_people_pane.stored_bytes = Some(directory_size(&SharedLibrary::KnownPeople.dir()));
        }
        let stored_bytes = self.known_people_pane.stored_bytes.flatten();
        let min_confidence = crate::swift_defaults::shared()
            .float(MIN_CONFIDENCE_KEY)
            .unwrap_or(MIN_CONFIDENCE as f64)
            .clamp(MIN_CONFIDENCE_RANGE.0, MIN_CONFIDENCE_RANGE.1);
        let fraction = ((min_confidence - MIN_CONFIDENCE_RANGE.0)
            / (MIN_CONFIDENCE_RANGE.1 - MIN_CONFIDENCE_RANGE.0)) as f32;
        let caption = |text: &'static str| {
            div().py_1().text_size(px(11.0)).text_color(rgb(TEXT_MUTED)).child(text)
        };
        let step_button = |id: &'static str, label: &'static str, enabled: bool| {
            div()
                .id(id)
                .size(px(22.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded_md()
                .bg(rgb(BG_CARD))
                .border_1()
                .border_color(rgb(BORDER_HAIRLINE))
                .text_xs()
                .text_color(if enabled { rgb(TEXT_PRIMARY) } else { rgb(TEXT_MUTED) })
                .when(enabled, |b| b.cursor_pointer().hover(|s| s.bg(rgb(BG_CARD_HOVER))))
                .child(label)
        };

        let confidence = div()
            .py_2()
            .flex()
            .flex_col()
            .gap_1p5()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(div().text_xs().text_color(rgb(TEXT_PRIMARY)).child(tr!("Auto-match Min Confidence")))
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(TEXT_SECONDARY))
                            .child(format!("{min_confidence:.2}")),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        step_button("kp-confidence-down", "−", min_confidence > MIN_CONFIDENCE_RANGE.0 + 1e-9)
                            .on_click(cx.listener(move |win, _, _, cx| {
                                win.set_known_people_min_confidence(stepped_confidence(min_confidence, -1), cx)
                            })),
                    )
                    .child(
                        div()
                            .flex_1()
                            .h(px(4.0))
                            .rounded_full()
                            .bg(rgb(BG_CARD_HOVER))
                            .child(div().h_full().w(gpui::relative(fraction)).rounded_full().bg(rgb(ACCENT_BLUE))),
                    )
                    .child(
                        step_button("kp-confidence-up", "+", min_confidence < MIN_CONFIDENCE_RANGE.1 - 1e-9)
                            .on_click(cx.listener(move |win, _, _, cx| {
                                win.set_known_people_min_confidence(stepped_confidence(min_confidence, 1), cx)
                            })),
                    ),
            )
            .child(caption(tr!("Lower values match more often; higher values reduce false matches.")))
            .children(super::caption_names::sync_shadow_note(&[MIN_CONFIDENCE_KEY]));

        let database = Self::labeled_row(
            tr!("Database"),
            if people == 0 { tr!("Empty").to_string() } else { tr!("%lld people, %lld samples", people, samples) },
        )
        .child(
            Self::pane_button("kp-settings-browse", tr!("Browse..."))
                .when(people == 0, |b| b.opacity(0.5))
                .when(people > 0, |b| {
                    b.on_click(cx.listener(|win, _, _, cx| win.open_known_people_window_from_settings(cx)))
                }),
        );

        let actions = div()
            .py_1p5()
            .flex()
            .items_center()
            .gap_2()
            .child(
                Self::pane_button("kp-save-all-folder", "")
                    .child(tr!("Save %lld Folder Named", named_in_folder))
                    .on_click(cx.listener(|win, _, _, cx| {
                        let saved = win.app.update(cx, |a, cx| a.save_all_named_clusters_to_known_people(cx));
                        win.known_people_pane.stored_bytes = None;
                        win.set_banner(true, tr!("Saved %lld named person(s) into Known People library", saved));
                        cx.notify();
                    })),
            )
            .child(Self::pane_button("kp-match-folder-now", tr!("Match Folder Now")).on_click(cx.listener(
                |win, _, _, cx| {
                    let matched = win.app.update(cx, |a, cx| a.match_folder_against_known_people(cx));
                    win.set_banner(true, tr!("Auto-matched %lld face group(s) in current folder", matched));
                    cx.notify();
                },
            )))
            .child(crate::app::people_library::render_people_library_menu(
                "kp-settings-people-library",
                self.known_people_pane.people_library_menu_open,
                cx,
            ))
            .child(div().flex_1())
            .child(
                div()
                    .id("kp-settings-clear")
                    .px_2p5()
                    .py_1()
                    .rounded_md()
                    .border_1()
                    .border_color(rgb(BORDER_HAIRLINE))
                    .text_xs()
                    .text_color(if people == 0 { rgb(TEXT_MUTED) } else { rgb(0xfca5a5) })
                    .when(people > 0, |b| {
                        b.cursor_pointer().hover(|s| s.bg(rgb(0x3a1c22))).on_click(cx.listener(
                            move |win, _, window, cx| win.confirm_clear_known_people(people, window, cx),
                        ))
                    })
                    .child(tr!("Clear Database")),
            );

        let known_people_card = self.render_group_card(tr!("Known People Database")).child(
            Self::card_body()
                .child(div().pt_2().child(caption(
                    tr!("After each scan, face groups are matched against your known people automatically."),
                )))
                .child(confidence)
                .child(Self::hairline())
                .child(database)
                .child(actions)
                .child(caption(
                    tr!("People Library import replaces the complete local library after confirmation. Legacy ZIP import only adds unseen UUIDs and does not restore renames or removals."),
                ))
                .child(caption(
                    tr!("Save Folder Named adds the named face groups of the open folder; Match Folder Now names this folder's groups from your known people."),
                )),
        );

        let data_card = self.render_group_card(tr!("Data Management")).child(
            Self::card_body()
                .child(Self::labeled_row(tr!("Known People"), tr!("%lld people, %lld face samples", people, samples)))
                .child(Self::labeled_row(
                    tr!("Stored size"),
                    stored_bytes.map(file_size_label).unwrap_or_else(|| tr!("Unavailable").to_string()),
                ))
                .when(stored_bytes.is_none(), |c| {
                    c.child(caption(
                        tr!("The storage folder could not be measured completely. Check that it is available and try again."),
                    ))
                    .child(Self::button_row().child(
                        Self::pane_button("kp-reload-size", tr!("Reload Stored Size")).on_click(cx.listener(
                            |win, _, _, cx| {
                                win.known_people_pane.stored_bytes = None;
                                cx.notify();
                            },
                        )),
                    ))
                })
                .child(Self::labeled_row(
                    tr!("Known People storage"),
                    if sync_enabled {
                        tr!("iCloud Drive › Aagedal Photo Agent › KnownPeople")
                    } else {
                        tr!("This Mac › Application Support › Aagedal Photo Agent › KnownPeople")
                    },
                ))
                .child(Self::labeled_row(
                    tr!("Folder scan storage"),
                    tr!("A hidden .face_data folder inside each scanned photo folder"),
                ))
                .child(caption(
                    tr!("Face detection and matching run on this Mac. Folder scan data includes face positions, face and optional clothing features, groups, and thumbnails. It remains until you use Delete Face Data in the Faces view or the auto-delete policy removes it after that folder is opened again."),
                ))
                .child(caption(
                    tr!("People Library export creates a complete directory package or ZIP archive with names, removals, face samples, reference thumbnails, and supported editor metadata. Legacy ZIP export is provided for additive transfer to older versions. Clear Database removes the active names, face samples, and reference thumbnails; it does not delete folder scan data or exported packages."),
                ))
                .when(sync_enabled, |c| {
                    c.child(caption(
                        tr!("Known People is currently stored in iCloud Drive. Clear it while sync is on to remove the active synced database. Turning sync off copies data back to this Mac but does not itself delete the existing iCloud files."),
                    ))
                }),
        );

        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(known_people_card)
            .child(data_card)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn confidence_steps_stay_on_swiftui_slider_grid() {
        assert!((stepped_confidence(0.32, 1) - 0.33).abs() < 1e-9);
        assert!((stepped_confidence(0.32, -1) - 0.32).abs() < 1e-9);
        assert!((stepped_confidence(0.65, 1) - 0.65).abs() < 1e-9);
        // An off-grid stored value snaps to the grid as it steps.
        assert!((stepped_confidence(0.4049, 1) - 0.41).abs() < 1e-9);
    }

    #[test]
    fn sizes_read_like_byte_count_formatter() {
        assert_eq!(file_size_label(512), "512 bytes");
        assert_eq!(file_size_label(1_500), "2 KB");
        assert_eq!(file_size_label(48_200_000), "48.2 MB");
        assert_eq!(file_size_label(2_340_000_000), "2.34 GB");
    }
}
