//! Library & Metadata › Watermarks (SwiftUI `WatermarksLibraryContent`): the shared Watermarks
//! library (`Watermarks/items/<UUID>/meta.json` + `image.png`, `<UUID>.deleted` tombstones),
//! with Import PNG, Delete, the name and the default placement used when the watermark is added
//! as a Develop layer.
//!
//! Writes follow SwiftUI's `WatermarkLibraryPersistenceService`: the PNG before `meta.json`
//! (the record-discovery boundary), `meta.json` pretty-printed with sorted keys and dates as
//! seconds since 2001, unknown keys kept; deletion writes the tombstone, then removes the item.
//! "Create Text…" (SwiftUI renders text to a PNG with AppKit) isn't ported.

use super::*;
use crate::app_paths::SharedLibrary;
use crate::swift_watermarks::{LibraryAsset, WatermarkDimension, WatermarkUnit, list_assets};
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};

fn items_dir() -> PathBuf {
    SharedLibrary::Watermarks.dir().join("items")
}

fn uuid_dir_name(id: uuid::Uuid) -> String {
    id.to_string().to_uppercase()
}

fn now_refdate() -> f64 {
    let unix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0);
    crate::swift_codable::unix_to_refdate(unix)
}

fn write_pretty_sorted(path: &Path, value: &Value) -> std::io::Result<()> {
    let text = crate::swift_codable::to_swift_json(value, crate::swift_codable::SwiftJsonFormat::PRETTY_SORTED);
    crate::swift_codable::write_atomic(path, text.as_bytes())
}

/// The editable fields of a watermark's `meta.json`.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct AssetEdit {
    pub name: String,
    pub size_dimension: WatermarkDimension,
    pub size_unit: WatermarkUnit,
    pub size_value: f64,
    pub margin_unit: WatermarkUnit,
    pub margin_value: f64,
}

impl AssetEdit {
    fn of(asset: &LibraryAsset) -> Self {
        Self {
            name: asset.name.clone(),
            size_dimension: asset.default_size_dimension,
            size_unit: asset.default_size_unit,
            size_value: asset.default_size_value,
            margin_unit: asset.default_margin_unit,
            margin_value: asset.default_margin_value,
        }
    }
}

/// Rewrites `meta.json` of `id` with `edit`, keeping every other key, and bumps `updatedAt`.
pub(super) fn save_asset_edit(items: &Path, id: uuid::Uuid, edit: &AssetEdit) -> Result<(), String> {
    let path = items.join(uuid_dir_name(id)).join("meta.json");
    let bytes = std::fs::read(&path).map_err(|e| format!("couldn't read meta.json ({e})"))?;
    let mut meta: Map<String, Value> = serde_json::from_slice(&bytes)
        .map_err(|e| format!("meta.json isn't valid ({e})"))?;
    meta.insert("name".into(), json!(edit.name));
    meta.insert("defaultSizeDimension".into(), json!(edit.size_dimension.code()));
    meta.insert("defaultSizeUnit".into(), json!(edit.size_unit.code()));
    meta.insert("defaultSizeValue".into(), json!(edit.size_value));
    meta.insert("defaultMarginUnit".into(), json!(edit.margin_unit.code()));
    meta.insert("defaultMarginValue".into(), json!(edit.margin_value));
    meta.insert("updatedAt".into(), json!(now_refdate()));
    write_pretty_sorted(&path, &Value::Object(meta)).map_err(|e| format!("couldn't write meta.json ({e})"))
}

const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";

/// SwiftUI `importPNG`: copies the PNG into a new item, then writes its `meta.json`.
pub(super) fn import_png(items: &Path, source: &Path) -> Result<uuid::Uuid, String> {
    let data = std::fs::read(source).map_err(|e| e.to_string())?;
    if !data.starts_with(PNG_SIGNATURE) {
        return Err("not a PNG image".into());
    }
    let (w, h) = image::load_from_memory_with_format(&data, image::ImageFormat::Png)
        .map(|img| (img.width(), img.height()))
        .map_err(|_| "not a PNG image".to_string())?;
    if w == 0 || h == 0 {
        return Err("not a PNG image".into());
    }
    let id = uuid::Uuid::new_v4();
    let dir = items.join(uuid_dir_name(id));
    let name = source
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "Watermark".into());
    let now = now_refdate();
    let meta = json!({
        "id": id.to_string().to_uppercase(),
        "name": name,
        "pixelWidth": w,
        "pixelHeight": h,
        "createdAt": now,
        "updatedAt": now,
        "defaultSizeDimension": "width",
        "defaultSizeUnit": "percent",
        "defaultSizeValue": 20.0,
        "defaultMarginUnit": "percent",
        "defaultMarginValue": 10.0,
    });
    let result = std::fs::create_dir_all(&dir)
        .and_then(|_| crate::swift_codable::write_atomic(&dir.join("image.png"), &data))
        .and_then(|_| write_pretty_sorted(&dir.join("meta.json"), &meta));
    if let Err(err) = result {
        let _ = std::fs::remove_dir_all(&dir);
        return Err(err.to_string());
    }
    Ok(id)
}

/// SwiftUI `delete`: the `<UUID>.deleted` tombstone first, then the item folder.
pub(super) fn delete_asset(items: &Path, id: uuid::Uuid) -> Result<(), String> {
    std::fs::create_dir_all(items).map_err(|e| e.to_string())?;
    let marker = json!({ "id": id.to_string().to_uppercase(), "deletedAt": now_refdate() });
    write_pretty_sorted(&items.join(format!("{}.deleted", uuid_dir_name(id))), &marker)
        .map_err(|e| format!("couldn't write the deletion marker ({e})"))?;
    let dir = items.join(uuid_dir_name(id));
    if dir.exists() {
        std::fs::remove_dir_all(&dir).map_err(|e| e.to_string())?;
    }
    Ok(())
}

const DIMENSIONS: [(WatermarkDimension, &str); 2] =
    [(WatermarkDimension::Width, "Width"), (WatermarkDimension::Height, "Height")];
const UNITS: [(WatermarkUnit, &str); 2] = [(WatermarkUnit::Percent, "Percent"), (WatermarkUnit::Pixel, "Pixels")];

impl SettingsWindow {
    fn selected_asset(&self, assets: &[LibraryAsset]) -> Option<LibraryAsset> {
        let id = self.summary_panes.selected_watermark?;
        assets.iter().find(|a| a.id == id).cloned()
    }

    pub(super) fn sync_watermark_name(&mut self) {
        let assets = list_assets(&items_dir());
        let name = self.selected_asset(&assets).map(|a| a.name).unwrap_or_default();
        self.summary_panes.watermark_name.set_value(name);
    }

    fn select_watermark(&mut self, id: Option<uuid::Uuid>) {
        if self.active_input == Some(SettingsInputId::SummaryPane(PaneInput::WatermarkName)) {
            self.commit_watermark_name();
            self.active_input = None;
        }
        self.summary_panes.selected_watermark = id;
        self.sync_watermark_name();
    }

    fn edit_selected_watermark(&mut self, change: impl FnOnce(&mut AssetEdit)) {
        let assets = list_assets(&items_dir());
        let Some(asset) = self.selected_asset(&assets) else {
            return;
        };
        let mut edit = AssetEdit::of(&asset);
        change(&mut edit);
        if edit == AssetEdit::of(&asset) {
            return;
        }
        self.summary_panes.watermark_message = match save_asset_edit(&items_dir(), asset.id, &edit) {
            Ok(()) => None,
            Err(err) => Some((false, tr!("The watermark couldn’t be saved: %@", err))),
        };
    }

    pub(super) fn commit_watermark_name(&mut self) {
        let name = self.summary_panes.watermark_name.value.trim().to_string();
        if name.is_empty() {
            self.sync_watermark_name();
            return;
        }
        self.edit_selected_watermark(|e| e.name = name);
    }

    fn import_watermarks(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let _ = window;
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(tr!("Import").into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = receiver.await else {
                return;
            };
            let _ = this.update(cx, |win, cx| {
                let items = items_dir();
                let mut failures = Vec::new();
                let mut last = None;
                for path in &paths {
                    match import_png(&items, path) {
                        Ok(id) => last = Some(id),
                        Err(err) => failures.push(format!("{}: {err}", path_file_name(path))),
                    }
                }
                if last.is_some() {
                    win.select_watermark(last);
                }
                win.summary_panes.watermark_message = if failures.is_empty() {
                    None
                } else {
                    let heading = if failures.len() == 1 {
                        tr!("Could not import 1 file:").to_string()
                    } else {
                        tr!("Could not import %lld files:", failures.len())
                    };
                    Some((false, std::iter::once(heading).chain(failures).collect::<Vec<_>>().join("\n")))
                };
                cx.notify();
            });
        })
        .detach();
    }

    fn confirm_delete_watermark(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.summary_panes.selected_watermark else {
            return;
        };
        let assets = list_assets(&items_dir());
        let name = self.selected_asset(&assets).map(|a| a.name).unwrap_or_default();
        let answer = window.prompt(
            gpui::PromptLevel::Warning,
            &tr!("Delete “%@”?", name),
            Some(
                tr!("This removes the watermark image from the library on all your devices. Develop layers already using it are marked “Missing watermark” and render without it, and exports of those photos report a warning."),
            ),
            &[gpui::PromptButton::new(tr!("Delete")), gpui::PromptButton::cancel(tr!("Cancel"))],
            cx,
        );
        cx.spawn(async move |this, cx| {
            if answer.await.ok() != Some(0) {
                return;
            }
            let _ = this.update(cx, |win, cx| {
                win.summary_panes.watermark_message = match delete_asset(&items_dir(), id) {
                    Ok(()) => None,
                    Err(err) => Some((false, tr!("The watermark couldn’t be deleted: %@", err))),
                };
                win.select_watermark(None);
                cx.notify();
            });
        })
        .detach();
    }

    fn render_watermark_editor(&self, asset: &LibraryAsset, cx: &mut Context<Self>) -> Div {
        let image = crate::swift_watermarks::asset_image_path(asset.id);
        let preview = if image.is_file() {
            div()
                .h(px(160.0))
                .w_full()
                .rounded_md()
                .bg(rgb(0x2a2a30))
                .flex()
                .items_center()
                .justify_center()
                .p_2()
                .child({ use gpui::StyledImage; gpui::img(image).max_h(px(144.0)).max_w_full().object_fit(gpui::ObjectFit::Contain) })
        } else {
            div()
                .h(px(60.0))
                .flex()
                .items_center()
                .justify_center()
                .child(Self::pane_caption(tr!("The image isn't on this computer yet (iCloud) or is missing.")))
        };
        let size_range = asset.default_size_unit.size_range();
        let margin_range = asset.default_margin_unit.margin_range();
        let unit_suffix = |u: WatermarkUnit| if u == WatermarkUnit::Percent { "%" } else { " px" };
        Self::card_body()
            .child(preview)
            .child(Self::form_row(
                tr!("Name"),
                div().w(px(240.0)).child(self.render_pane_input(PaneInput::WatermarkName, tr!("Name"), cx)),
            ))
            .child(Self::labeled_row(tr!("Size"), tr!("%lld × %lld px", asset.pixel_width, asset.pixel_height)))
            .child(Self::hairline())
            .child(
                div()
                    .pt_1p5()
                    .text_size(px(11.0))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(rgb(TEXT_SECONDARY))
                    .child(tr!("Default Placement")),
            )
            .child(Self::form_row(
                tr!("Dimension"),
                Self::choice_chips("wm-dim", &DIMENSIONS, asset.default_size_dimension, |w, v, _| w.edit_selected_watermark(|e| e.size_dimension = v), cx),
            ))
            .child(Self::form_row(
                tr!("Size"),
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(Self::choice_chips("wm-size-unit", &UNITS, asset.default_size_unit, |w, v, _| {
                        w.edit_selected_watermark(|e| {
                            e.size_unit = v;
                            let (lo, hi) = v.size_range();
                            e.size_value = e.size_value.clamp(lo, hi);
                        })
                    }, cx))
                    .child(Self::stepper(
                        "wm-size",
                        format!("{:.0}{}", asset.default_size_value, unit_suffix(asset.default_size_unit)),
                        asset.default_size_value,
                        size_range,
                        1.0,
                        if asset.default_size_unit == WatermarkUnit::Percent { 5.0 } else { 50.0 },
                        |w, v, _| w.edit_selected_watermark(|e| e.size_value = v.round()),
                        cx,
                    )),
            ))
            .child(Self::form_row(
                tr!("Margin"),
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(Self::choice_chips("wm-margin-unit", &UNITS, asset.default_margin_unit, |w, v, _| {
                        w.edit_selected_watermark(|e| {
                            e.margin_unit = v;
                            let (lo, hi) = v.margin_range();
                            e.margin_value = e.margin_value.clamp(lo, hi);
                        })
                    }, cx))
                    .child(Self::stepper(
                        "wm-margin",
                        format!("{:.0}{}", asset.default_margin_value, unit_suffix(asset.default_margin_unit)),
                        asset.default_margin_value,
                        margin_range,
                        1.0,
                        if asset.default_margin_unit == WatermarkUnit::Percent { 5.0 } else { 50.0 },
                        |w, v, _| w.edit_selected_watermark(|e| e.margin_value = v.round()),
                        cx,
                    )),
            ))
            .child(Self::pane_caption(
                tr!("Applied when this watermark is added as a new layer in the edit view. Doesn't change layers you've already added."),
            ))
    }

    pub(in crate::settings_window) fn render_watermarks_pane(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let assets = list_assets(&items_dir());
        if self.summary_panes.selected_watermark.is_some() && self.selected_asset(&assets).is_none() {
            self.summary_panes.selected_watermark = None;
        }
        let selected = self.selected_asset(&assets);

        let mut list = Self::card_body();
        if assets.is_empty() {
            list = list.child(Self::pane_caption(tr!("No watermarks yet")));
        }
        for (i, asset) in assets.iter().enumerate() {
            let id = asset.id;
            let active = selected.as_ref().is_some_and(|s| s.id == id);
            list = list.child(
                div()
                    .id(ElementId::Name(SharedString::from(format!("wm-row-{i}"))))
                    .px_2()
                    .py_1()
                    .rounded_sm()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .when(active, |d| d.bg(rgb(ACCENT_BLUE_DIM)))
                    .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                    .cursor_pointer()
                    .on_click(cx.listener(move |win, _, _, cx| {
                        win.select_watermark(Some(id));
                        cx.notify();
                    }))
                    .child(div().text_xs().text_color(rgb(TEXT_PRIMARY)).child(asset.name.clone()))
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(rgb(TEXT_MUTED))
                            .child(format!("{} × {}", asset.pixel_width, asset.pixel_height)),
                    ),
            );
        }
        list = list
            .children(Self::pane_message(&self.summary_panes.watermark_message))
            .child(
                Self::button_row()
                    .child(
                        Self::pane_button("wm-import", tr!("Import PNG…"))
                            .on_click(cx.listener(|win, _, window, cx| win.import_watermarks(window, cx))),
                    )
                    .when(selected.is_some(), |row| {
                        row.child(
                            Self::pane_button("wm-delete", tr!("Delete…"))
                                .on_click(cx.listener(|win, _, window, cx| win.confirm_delete_watermark(window, cx))),
                        )
                    }),
            );

        let editor = match &selected {
            Some(asset) => self.render_watermark_editor(asset, cx),
            None => Self::card_body().child(Self::pane_caption(
                tr!("No Watermark Selected. Import a PNG or select one from the list."),
            )),
        };

        let with_watermark: Vec<crate::export::ExportPreset> = self
            .app
            .read(cx)
            .export_presets_for_settings()
            .iter()
            .filter(|p| p.watermark_enabled)
            .cloned()
            .collect();
        let mut presets = Self::card_body();
        if with_watermark.is_empty() {
            presets = presets.child(Self::pane_caption(tr!("No export preset adds a watermark.")));
        }
        for p in &with_watermark {
            let kind = match (&p.watermark_image_path, p.watermark_text.trim().is_empty()) {
                (Some(img), _) => tr!("Image: %@", path_file_name(img)),
                (None, false) => tr!("Text: “%@”", p.watermark_text.trim()),
                (None, true) => tr!("Empty").to_string(),
            };
            presets = presets.child(Self::labeled_row(
                p.name.clone(),
                tr!("%1$@ · %2$@ · %3$lld%% opacity", kind, p.watermark_position.label(), (p.watermark_opacity * 100.0).round() as i64),
            ));
        }
        presets = presets.child(Self::button_row().child(
            Self::pane_button("watermarks-open-export", tr!("Edit Export Presets…"))
                .on_click(cx.listener(|win, _, _, cx| win.open_export_drawer(cx))),
        ));

        Self::pane_stack()
            .child(self.render_group_card(tr!("Watermarks")).child(list))
            .child(self.render_group_card(tr!("Selected Watermark")).child(editor))
            .child(Self::pane_caption(
                tr!("Shared with Photo Agent's Watermarks library. Add a library watermark to a photo as a Develop layer. Creating text watermarks (Create Text…) is only in Photo Agent for now."),
            ))
            .child(self.render_group_card(tr!("Export Preset Watermarks (this app)")).child(presets))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn option_labels_are_translated() {
        super::super::assert_labels_translated(
            DIMENSIONS.iter().map(|(_, l)| *l).chain(UNITS.iter().map(|(_, l)| *l)),
            &[],
        );
    }

    fn png_bytes(w: u32, h: u32) -> Vec<u8> {
        let img = image::RgbaImage::from_pixel(w, h, image::Rgba([255, 0, 0, 128]));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    #[test]
    fn import_edit_and_delete_follow_swiftui_layout() {
        let root = std::env::temp_dir().join(format!("apa-wm-{}", uuid::Uuid::new_v4()));
        let items = root.join("items");
        let src = root.join("Station Bug.png");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(&src, png_bytes(40, 20)).unwrap();
        std::fs::write(root.join("fake.png"), b"not a png").unwrap();
        assert!(import_png(&items, &root.join("fake.png")).is_err());

        let id = import_png(&items, &src).unwrap();
        let dir = items.join(id.to_string().to_uppercase());
        assert!(dir.join("image.png").is_file());
        let meta: Value = serde_json::from_slice(&std::fs::read(dir.join("meta.json")).unwrap()).unwrap();
        assert_eq!(meta["name"], "Station Bug");
        assert_eq!(meta["pixelWidth"], 40);
        assert!(meta["createdAt"].as_f64().unwrap() > 700_000_000.0, "seconds since 2001");

        let assets = list_assets(&items);
        assert_eq!(assets.len(), 1);
        assert_eq!(assets[0].id, id);

        // Unknown keys survive an edit.
        let mut raw: Map<String, Value> = serde_json::from_value(meta).unwrap();
        raw.insert("futureKey".into(), json!(7));
        write_pretty_sorted(&dir.join("meta.json"), &Value::Object(raw)).unwrap();
        let mut edit = AssetEdit::of(&list_assets(&items)[0]);
        edit.name = "Bug".into();
        edit.size_unit = WatermarkUnit::Pixel;
        edit.size_value = 300.0;
        save_asset_edit(&items, id, &edit).unwrap();
        let text = std::fs::read_to_string(dir.join("meta.json")).unwrap();
        assert!(text.contains("\"futureKey\" : 7"), "{text}");
        let asset = &list_assets(&items)[0];
        assert_eq!(asset.name, "Bug");
        assert_eq!(asset.default_size_unit, WatermarkUnit::Pixel);
        assert_eq!(asset.default_size_value, 300.0);

        delete_asset(&items, id).unwrap();
        assert!(!dir.exists());
        assert!(items.join(format!("{}.deleted", id.to_string().to_uppercase())).is_file());
        assert!(list_assets(&items).is_empty());
        let _ = std::fs::remove_dir_all(root);
    }
}
