//! SwiftUI's Metadata Review (`MainViewMode.metadataReview`, MetadataReviewView.swift): a
//! scrolling list of the browser's visible photos, each row a thumbnail and file name beside a
//! grid of the metadata fields, with SwiftUI's requirement validation under each cell
//! ("Blocker: Headline is required.").
//!
//! In Rust this is a sub-mode of the Organize browser: the filter toolbar and the inspector stay,
//! and the top bar shows a Back button. The selected row edits in place through the same form
//! buffers as the inspector, so edits save exactly as they do there. Clicking a cell in another
//! row selects that photo and puts the caret in the field.

use super::commands::{ContextKeyLayer, KeyOutcome, KeyPress};
use super::*;
use crate::keyboard::KeyMods;
use crate::metadata_review_fields::{editorial_issue, name_list_hint};
use gpui::{AnyElement, ListAlignment, ListOffset, ListState, list};
use std::cell::RefCell;

/// SwiftUI's thumbnail frame (112 × 84) and adaptive grid column (185–320).
const THUMB_W: f32 = 112.0;
const THUMB_H: f32 = 84.0;
const CELL_MIN_W: f32 = 185.0;
const CELL_MAX_W: f32 = 320.0;

const BLOCKER_RED: u32 = 0xef4444;

pub(crate) struct MetadataReviewState {
    pub(crate) active: bool,
    list: ListState,
    /// The visible photo indices the list was laid out for.
    rows: RefCell<Rc<Vec<usize>>>,
}

impl Default for MetadataReviewState {
    fn default() -> Self {
        Self { active: false, list: ListState::new(0, ListAlignment::Top, px(600.0)), rows: RefCell::default() }
    }
}

/// Esc leaves Metadata Review when no text field has the caret.
pub(super) const METADATA_REVIEW_LAYER: ContextKeyLayer = ContextKeyLayer {
    name: "metadata-review",
    is_active: |app| app.mode == ViewMode::Browser && app.structure.review.active,
    handle: handle_review_key,
};

fn handle_review_key(
    app: &mut PhotoApp,
    press: &KeyPress,
    _window: &mut Window,
    cx: &mut Context<PhotoApp>,
) -> KeyOutcome {
    if press.chord.key == "escape" && press.chord.modifiers == KeyMods::NONE && app.active_input.is_none() {
        app.close_metadata_review(cx);
        return KeyOutcome::Handled;
    }
    KeyOutcome::Ignored
}

/// SwiftUI `MetadataValidationSeverity` (the review only produces blockers and warnings).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReviewSeverity {
    Blocker,
    Warning,
}

impl ReviewSeverity {
    fn name(self) -> &'static str {
        match self {
            ReviewSeverity::Blocker => tr!("Blocker"),
            ReviewSeverity::Warning => tr!("Warning"),
        }
    }

    fn color(self) -> u32 {
        match self {
            ReviewSeverity::Blocker => BLOCKER_RED,
            ReviewSeverity::Warning => ACCENT_ORANGE,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReviewFailure {
    pub(crate) severity: ReviewSeverity,
    pub(crate) message: String,
}

impl ReviewFailure {
    /// SwiftUI `MetadataReviewFieldFailure.accessibleDescription`.
    pub(crate) fn description(&self) -> String {
        format!("{}: {}", self.severity.name(), self.message)
    }
}

/// SwiftUI `MetadataReviewValidation.failures` for one field: the field's requirement level
/// (Required fails as a blocker, Recommended as a warning, when empty or shorter than the minimum
/// length), then the editorial rules SwiftUI always applies (ISO country code, urgency 1–8, IPTC
/// Scene NewsCodes, an http(s) rights URL). Blockers come first.
pub(crate) fn review_failures(
    field: MetadataFieldId,
    value: &str,
    is_empty: bool,
    level: MetadataRequirementLevel,
    minimum_length: usize,
) -> Vec<ReviewFailure> {
    let name = field.localized_name();
    let mut failures = Vec::new();
    let severity = match level {
        MetadataRequirementLevel::Optional => None,
        MetadataRequirementLevel::Recommended => Some(ReviewSeverity::Warning),
        MetadataRequirementLevel::Required => Some(ReviewSeverity::Blocker),
    };
    if let Some(severity) = severity {
        if is_empty {
            failures.push(ReviewFailure { severity, message: tr!("%@ is required.", name) });
        }
        let trimmed = value.trim();
        let length = trimmed.chars().count();
        if minimum_length > 0 && !trimmed.is_empty() && length < minimum_length {
            failures.push(ReviewFailure {
                severity,
                message: tr!("%@ must contain at least %lld characters. Current length: %lld.", name, minimum_length, length),
            });
        }
    }
    if let Some((message, detail)) = editorial_issue(field, value) {
        failures.push(ReviewFailure { severity: ReviewSeverity::Blocker, message: format!("{message} {detail}") });
    }
    failures.sort_by_key(|f| f.severity != ReviewSeverity::Blocker);
    failures
}

/// SwiftUI `MetadataFieldID.reviewTextValue`: lists joined with ", ", names with "; ".
pub(crate) fn review_text(field: MetadataFieldId, meta: &PhotoMetadata) -> String {
    crate::metadata_review_fields::review_text(field, meta)
}

/// The form field that edits `field` (the add-field for keyword and person lists).
pub(crate) fn review_input(field: MetadataFieldId) -> InputFieldId {
    use MetadataFieldId as F;
    match field {
        F::Headline => InputFieldId::Headline,
        F::Description => InputFieldId::Description,
        F::ExtendedDescription => InputFieldId::ExtendedDescription,
        F::Keywords => InputFieldId::AddKeyword,
        F::PersonShown => InputFieldId::AddPerson,
        F::OrganisationShownName => InputFieldId::OrganisationInImage,
        F::OrganisationShownCode => InputFieldId::OrganisationInImageCode,
        F::Urgency => InputFieldId::Urgency,
        F::SceneCode => InputFieldId::SceneCodes,
        F::SubjectCode => InputFieldId::SubjectCodes,
        F::MediaTopic => InputFieldId::MediaTopics,
        F::Genre => InputFieldId::Genres,
        F::Creator => InputFieldId::Creator,
        F::CreatorJobTitle => InputFieldId::CreatorJobTitle,
        F::DescriptionWriter => InputFieldId::CaptionWriter,
        F::Credit => InputFieldId::Credit,
        F::Copyright => InputFieldId::Copyright,
        F::RightsUsageTerms => InputFieldId::RightsUsageTerms,
        F::WebStatementOfRights => InputFieldId::WebStatement,
        F::DigitalImageGuid => InputFieldId::DigitalImageGuid,
        F::ImageSupplierImageId => InputFieldId::ImageSupplierImageId,
        F::ImageSupplier => InputFieldId::ImageSupplierName,
        F::JobId => InputFieldId::JobId,
        F::DateCreated => InputFieldId::DateCreated,
        F::City => InputFieldId::LocCreatedCity,
        F::Sublocation => InputFieldId::LocCreatedSublocation,
        F::ProvinceState => InputFieldId::LocCreatedState,
        F::Country => InputFieldId::LocCreatedCountry,
        F::CountryCode => InputFieldId::LocCreatedCountryCode,
        F::Event => InputFieldId::Event,
        F::Instructions => InputFieldId::Instructions,
        F::Source => InputFieldId::Source,
    }
}

fn is_list_field(field: MetadataFieldId) -> bool {
    matches!(field, MetadataFieldId::Keywords | MetadataFieldId::PersonShown)
}

/// SwiftUI `usesReviewNameListSeparator`.
fn uses_name_separator(field: MetadataFieldId) -> bool {
    matches!(field, MetadataFieldId::PersonShown | MetadataFieldId::OrganisationShownName)
}

impl MetadataForm {
    /// The vocabulary list buffers and the fields they edit.
    pub(super) fn vocabulary_buffers(&mut self) -> [(MetadataFieldId, &mut TextFieldBuffer); 5] {
        [
            (MetadataFieldId::OrganisationShownCode, &mut self.organisation_in_image_code),
            (MetadataFieldId::SceneCode, &mut self.scene_codes),
            (MetadataFieldId::SubjectCode, &mut self.subject_codes),
            (MetadataFieldId::MediaTopic, &mut self.media_topics),
            (MetadataFieldId::Genre, &mut self.genres),
        ]
    }

    /// The buffer a single-line review cell edits for `field` (not the keyword and person lists).
    fn review_buffer(&self, field: MetadataFieldId) -> Option<&TextFieldBuffer> {
        use MetadataFieldId as F;
        Some(match field {
            F::Headline => &self.headline,
            F::Description => &self.description,
            F::ExtendedDescription => &self.extended_description,
            F::Keywords | F::PersonShown => return None,
            F::OrganisationShownName => &self.organisation_in_image,
            F::OrganisationShownCode => &self.organisation_in_image_code,
            F::Urgency => &self.urgency,
            F::SceneCode => &self.scene_codes,
            F::SubjectCode => &self.subject_codes,
            F::MediaTopic => &self.media_topics,
            F::Genre => &self.genres,
            F::Creator => &self.creator,
            F::CreatorJobTitle => &self.creator_job_title,
            F::DescriptionWriter => &self.caption_writer,
            F::Credit => &self.credit,
            F::Copyright => &self.copyright,
            F::RightsUsageTerms => &self.rights_usage_terms,
            F::WebStatementOfRights => &self.web_statement,
            F::DigitalImageGuid => &self.digital_image_guid,
            F::ImageSupplierImageId => &self.image_supplier_image_id,
            F::ImageSupplier => &self.image_supplier_name,
            F::JobId => &self.job_id,
            F::DateCreated => &self.date_created,
            F::City => &self.loc_created_city,
            F::Sublocation => &self.loc_created_sublocation,
            F::ProvinceState => &self.loc_created_state,
            F::Country => &self.loc_created_country,
            F::CountryCode => &self.loc_created_country_code,
            F::Event => &self.event,
            F::Instructions => &self.instructions,
            F::Source => &self.source,
        })
    }
}

impl PhotoApp {
    /// View › Metadata Review (SwiftUI `openMetadataReview`).
    pub(super) fn open_metadata_review(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.exit_loupe_fullscreen_if_needed(window);
        if self.mode != ViewMode::Browser {
            self.return_to_organize_workspace(cx);
        }
        self.structure.review.active = true;
        // Lay the list out for the current photos and bring the selected one into view.
        let visible = self.visible_indices();
        let reveal = self.primary_index.and_then(|p| visible.iter().position(|&v| v == p));
        let state = &self.structure.review;
        state.list.reset(visible.len());
        *state.rows.borrow_mut() = Rc::new(visible);
        if let Some(row) = reveal {
            state.list.scroll_to_reveal_item(row);
        }
        cx.notify();
    }

    /// "Back to Browser".
    pub(super) fn close_metadata_review(&mut self, cx: &mut Context<Self>) {
        self.structure.review.active = false;
        cx.notify();
    }

    /// The inspector's editors for the vocabulary lists SwiftUI edits in its metadata panel
    /// (Organisation Shown Code, Scene Code, Subject Code, Media Topic, Genre).
    pub(super) fn vocabulary_text_boxes(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        [
            (InputFieldId::OrganisationInImageCode, &self.form.organisation_in_image_code, tr!("Organisation Shown Code (comma separated)")),
            (InputFieldId::SceneCodes, &self.form.scene_codes, tr!("Scene Code (e.g. 010200)")),
            (InputFieldId::SubjectCodes, &self.form.subject_codes, tr!("Subject Code (e.g. 15054000)")),
            (InputFieldId::MediaTopics, &self.form.media_topics, tr!("Media Topic (e.g. 20000523)")),
            (InputFieldId::Genres, &self.form.genres, tr!("Genre (e.g. Interview)")),
        ]
        .into_iter()
        .map(|(id, buf, placeholder)| self.render_text_box(id, buf, placeholder, false, cx).into_any_element())
        .collect()
    }

    /// Whether `idx` is the single selected photo, whose row edits the live form.
    fn review_row_is_live(&self, idx: usize) -> bool {
        self.selected_indices.len() == 1 && self.selected_indices.contains(&idx) && self.primary_index == Some(idx)
    }

    /// The text and emptiness of `field` for the live row, read from the form buffers.
    fn review_live_value(&self, field: MetadataFieldId) -> (String, bool) {
        match field {
            MetadataFieldId::Keywords => (self.form.keywords.join(", "), self.form.keywords.is_empty()),
            MetadataFieldId::PersonShown => (self.form.person_shown.join("; "), self.form.person_shown.is_empty()),
            _ => {
                let value = self.form.review_buffer(field).map(|b| b.value.clone()).unwrap_or_default();
                let empty = value.trim().is_empty();
                (value, empty)
            }
        }
    }

    /// SwiftUI `metadataMinimumLengths` for `field` (Settings edit Headline and Description).
    fn review_minimum_length(&self, field: MetadataFieldId) -> usize {
        match field {
            MetadataFieldId::Headline => self.headline_min_len,
            MetadataFieldId::Description => self.description_min_len,
            _ => self.metadata_minimum_lengths.get(&format!("{field:?}")).copied().unwrap_or(0),
        }
    }

    fn review_level(&self, field: MetadataFieldId) -> MetadataRequirementLevel {
        let levels = &self.metadata_field_requirements;
        // No required field configured: SwiftUI's defaults (`defaultCheckedFields`) apply, as in
        // `evaluate_configured_required_fields`.
        if !levels.values().any(|&l| l == MetadataRequirementLevel::Required)
            && matches!(
                field,
                MetadataFieldId::Headline | MetadataFieldId::Description | MetadataFieldId::Creator | MetadataFieldId::Copyright
            )
        {
            return MetadataRequirementLevel::Required;
        }
        levels.get(&format!("{field:?}")).copied().unwrap_or_default()
    }

    /// Selects the row's photo (SwiftUI's row tap), optionally putting the caret in `field`.
    fn select_review_row(
        &mut self,
        idx: usize,
        field: Option<MetadataFieldId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.review_row_is_live(idx) {
            self.select_photo(idx, false, false, window, cx);
        }
        if let Some(field) = field {
            let id = review_input(field);
            self.active_input = Some(id);
            if id.supports_variables() {
                self.variable_target_field = id;
            }
        }
        cx.notify();
    }

    pub(super) fn render_metadata_review(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let visible = self.visible_indices();
        let count = visible.len();
        let state = &self.structure.review;
        {
            let mut rows = state.rows.borrow_mut();
            if **rows != visible {
                // Sorting and filtering keep the photo at the top of the list where it is (SwiftUI's
                // lazy stack keeps its place) instead of jumping back to the first row.
                let top = state.list.logical_scroll_top();
                let anchor = rows.get(top.item_ix).and_then(|idx| visible.iter().position(|v| v == idx));
                *rows = Rc::new(visible);
                state.list.reset(count);
                if count > 0 {
                    let (item_ix, offset_in_item) = match anchor {
                        Some(ix) => (ix, top.offset_in_item),
                        None => (top.item_ix.min(count - 1), px(0.0)),
                    };
                    state.list.scroll_to(ListOffset { item_ix, offset_in_item });
                }
            }
        }
        let rows = state.rows.borrow().clone();

        let header = div()
            .w_full()
            .flex_shrink_0()
            .px_3()
            .py_2()
            .flex()
            .items_center()
            .gap_3()
            .border_b_1()
            .border_color(rgb(BORDER_SUBTLE))
            .child(
                div()
                    .id("mr-back")
                    .h(px(24.0))
                    .px_2()
                    .rounded_md()
                    .bg(rgb(BG_CARD))
                    .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap_1()
                    .text_xs()
                    .text_color(rgb(TEXT_PRIMARY))
                    .tooltip(make_tooltip(tr!("Exit Metadata Review and return to the browser")))
                    .on_click(cx.listener(|app, _, _, cx| app.close_metadata_review(cx)))
                    .child(icons::icon(icons::CHEVRON_LEFT, 11.0, TEXT_SECONDARY))
                    .child(tr!("Back to Browser")),
            )
            .child(div().text_sm().font_weight(gpui::FontWeight::SEMIBOLD).child(tr!("Metadata Review")))
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(TEXT_MUTED))
                    .child(if count == 1 { tr!("1 photo").to_string() } else { format!("{count} photos") }),
            );

        let body = if count == 0 {
            div()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_1()
                .child(div().text_base().text_color(rgb(TEXT_PRIMARY)).child(tr!("No Photos to Review")))
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(TEXT_MUTED))
                        .child(tr!("Open a folder or adjust the current filters.")),
                )
                .into_any_element()
        } else {
            let entity = cx.entity().downgrade();
            list(state.list.clone(), move |ix, _window, cx| {
                let Some(&idx) = rows.get(ix) else {
                    return div().into_any_element();
                };
                entity
                    .update(cx, |app, cx| app.render_metadata_review_row(idx, cx))
                    .unwrap_or_else(|_| div().into_any_element())
            })
            .flex_1()
            .w_full()
            .into_any_element()
        };

        div()
            .id("metadata-review")
            .flex_1()
            .h_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(rgb(BG_CANVAS))
            .child(header)
            .child(body)
    }

    fn render_metadata_review_row(&mut self, idx: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(entry) = self.photos.get(idx) else {
            return div().into_any_element();
        };
        let live = self.review_row_is_live(idx);
        let selected = self.selected_indices.contains(&idx);
        let meta = self.metadata_map.get(&entry.path);
        let thumb = self.thumbnails.get(&entry.path).map(|t| t.image.clone());
        let failed_thumb = self.failed_thumbnails.contains(&entry.path);
        let file_name = entry.file_name.clone();

        let cells: Vec<AnyElement> = MetadataFieldId::USER_SELECTABLE
            .into_iter()
            .map(|field| {
                let (value, is_empty) = if live {
                    self.review_live_value(field)
                } else {
                    let value = meta.map(|m| review_text(field, m)).unwrap_or_default();
                    let empty = meta.map(|m| field.is_missing_in(m)).unwrap_or(true);
                    (value, empty)
                };
                self.render_review_cell(idx, field, value, is_empty, live, cx)
            })
            .collect();

        div()
            .w_full()
            .px_3()
            .pt(px(10.0))
            .child(
                div()
                    .id(ElementId::Name(SharedString::from(format!("mr-row-{idx}"))))
                    .w_full()
                    .p(px(10.0))
                    .rounded(px(9.0))
                    .bg(rgb(BG_SURFACE))
                    .border(px(if selected { 2.0 } else { 1.0 }))
                    .border_color(rgb(if selected { ACCENT_BLUE } else { BORDER_SUBTLE }))
                    .flex()
                    .items_start()
                    .gap(px(14.0))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |app, _, window, cx| app.select_review_row(idx, None, window, cx)),
                    )
                    .child(
                        div()
                            .w(px(THUMB_W))
                            .flex_shrink_0()
                            .flex()
                            .flex_col()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .w(px(THUMB_W))
                                    .h(px(THUMB_H))
                                    .rounded(px(6.0))
                                    .overflow_hidden()
                                    .bg(rgb(0x1b1b1d))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(match thumb {
                                        Some(image) => img(image).size_full().object_fit(ObjectFit::Contain).into_any_element(),
                                        None => div()
                                            .text_xs()
                                            .text_color(rgb(TEXT_MUTED))
                                            .child(if failed_thumb { tr!("No Preview") } else { tr!("Loading...") })
                                            .into_any_element(),
                                    }),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .line_clamp(2)
                                    .child(file_name),
                            ),
                    )
                    .child(div().flex_1().min_w_0().flex().flex_wrap().gap(px(8.0)).children(cells)),
            )
            .into_any_element()
    }

    fn render_review_cell(
        &self,
        idx: usize,
        field: MetadataFieldId,
        value: String,
        is_empty: bool,
        live: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let level = self.review_level(field);
        let minimum = self.review_minimum_length(field);
        let failures = review_failures(field, &value, is_empty, level, minimum);
        let border = failures.first().map(|f| f.severity.color());
        let input = review_input(field);
        let multiline = matches!(field, MetadataFieldId::Description | MetadataFieldId::ExtendedDescription);
        let placeholder = if uses_name_separator(field) { tr!("Missing (separate names with ;)") } else { tr!("Missing") };
        let hint = name_list_hint(field, &value);

        let label = div()
            .flex()
            .items_center()
            .gap_1()
            .child(
                div()
                    .text_xs()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(rgb(TEXT_SECONDARY))
                    .child(field.localized_name()),
            )
            .when(minimum > 0 && level != MetadataRequirementLevel::Optional, |row| {
                row.child(div().text_xs().text_color(rgb(TEXT_MUTED)).child(format!("min {minimum}")))
            });

        let live_buffer = if live { self.form.review_buffer(field) } else { None };
        let editor: AnyElement = if let Some(buf) = live_buffer {
            div()
                .w_full()
                .rounded(px(5.0))
                .when_some(border, |d, color| d.border_1().border_color(rgb(color)))
                .child(self.render_text_box(input, buf, placeholder, multiline, cx))
                .into_any_element()
        } else {
            let shown = if is_empty && value.trim().is_empty() { placeholder.to_string() } else { value.clone() };
            let mut text = div()
                .id(ElementId::Name(SharedString::from(format!("mr-cell-{idx}-{field:?}"))))
                .w_full()
                .min_h(px(if multiline { 46.0 } else { 26.0 }))
                .px_2()
                .py_1()
                .rounded(px(5.0))
                .bg(rgb(BG_INPUT))
                .border(px(if border.is_some() { 2.0 } else { 1.0 }))
                .border_color(rgb(border.unwrap_or(BORDER_SUBTLE)))
                .text_xs()
                .text_color(rgb(if is_empty { TEXT_MUTED } else { TEXT_PRIMARY }))
                .cursor_text()
                .line_clamp(if multiline { 5 } else { 2 })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |app, _, window, cx| {
                        cx.stop_propagation();
                        app.select_review_row(idx, Some(field), window, cx);
                    }),
                )
                .child(shown);
            if !value.is_empty() {
                text = text.tooltip(make_tooltip(value.clone()));
            }
            let add_box = (live && is_list_field(field)).then(|| {
                let (buf, hint) = if field == MetadataFieldId::Keywords {
                    (&self.form.add_keyword, tr!("Add keyword"))
                } else {
                    (&self.form.add_person, tr!("Add person"))
                };
                self.render_text_box(input, buf, hint, false, cx)
            });
            div().w_full().flex().flex_col().gap(px(3.0)).child(text).children(add_box).into_any_element()
        };

        div()
            .flex_grow(1.0)
            .flex_basis(px(CELL_MIN_W))
            .min_w(px(CELL_MIN_W))
            .max_w(px(CELL_MAX_W))
            .flex()
            .flex_col()
            .gap(px(3.0))
            .child(label)
            .child(editor)
            .children(hint.map(|hint| div().text_xs().text_color(rgb(TEXT_MUTED)).child(format!("ⓘ {hint}"))))
            .children(failures.into_iter().map(|failure| {
                div()
                    .text_xs()
                    .text_color(rgb(failure.severity.color()))
                    .child(failure.description())
            }))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn optional_fields_never_fail() {
        let failures =
            review_failures(MetadataFieldId::Headline, "", true, MetadataRequirementLevel::Optional, 20);
        assert!(failures.is_empty());
    }

    #[test]
    fn required_and_recommended_use_swiftui_wording() {
        let required =
            review_failures(MetadataFieldId::Headline, "", true, MetadataRequirementLevel::Required, 0);
        assert_eq!(required.len(), 1);
        assert_eq!(required[0].description(), "Blocker: Headline is required.");

        let recommended =
            review_failures(MetadataFieldId::PersonShown, "", true, MetadataRequirementLevel::Recommended, 0);
        assert_eq!(recommended[0].description(), "Warning: Person Shown is required.");
    }

    #[test]
    fn minimum_length_counts_trimmed_characters() {
        let short = review_failures(
            MetadataFieldId::Description,
            "  Ålesund  ",
            false,
            MetadataRequirementLevel::Required,
            10,
        );
        assert_eq!(
            short[0].description(),
            "Blocker: Description must contain at least 10 characters. Current length: 7."
        );
        let long_enough = review_failures(
            MetadataFieldId::Description,
            "Ålesund harbour",
            false,
            MetadataRequirementLevel::Required,
            10,
        );
        assert!(long_enough.is_empty());
    }

    #[test]
    fn editorial_rules_fail_as_blockers_ahead_of_warnings() {
        // An empty field only fails its requirement; the vocabulary rules skip empty values.
        let empty = review_failures(MetadataFieldId::CountryCode, "", true, MetadataRequirementLevel::Recommended, 0);
        assert_eq!(empty.len(), 1);
        assert_eq!(empty[0].description(), "Warning: Country Code is required.");

        let urgency = review_failures(MetadataFieldId::Urgency, "9", false, MetadataRequirementLevel::Recommended, 3);
        assert_eq!(
            urgency[0].description(),
            "Blocker: Urgency must be a value from 1 (most urgent) through 8 (least urgent). Rejected canonical value count: 1."
        );
        assert_eq!(urgency[1].severity, ReviewSeverity::Warning);
        // Optional fields still get the editorial rules.
        let url = review_failures(MetadataFieldId::WebStatementOfRights, "example.com", false, MetadataRequirementLevel::Optional, 0);
        assert_eq!(
            url[0].description(),
            "Blocker: Web Statement of Rights must be an HTTP or HTTPS URL. Value does not match the configured expression."
        );
    }

    #[test]
    fn every_review_field_has_an_editor_and_a_swiftui_raw_value() {
        let form = MetadataForm::default();
        let mut raws = std::collections::HashSet::new();
        for field in MetadataFieldId::USER_SELECTABLE {
            assert!(form.review_buffer(field).is_some() || is_list_field(field), "{field:?}");
            let _ = review_input(field);
            assert!(raws.insert(crate::swift_settings::metadata_field_raw(field)));
        }
        assert_eq!(raws.len(), 32);
        let mut sorted = MetadataFieldId::DEFAULT_ORDER.to_vec();
        sorted.sort_by_key(|f| MetadataFieldId::USER_SELECTABLE.iter().position(|u| u == f));
        assert_eq!(sorted, MetadataFieldId::USER_SELECTABLE);
    }

    #[test]
    fn vocabulary_buffers_load_and_write_back() {
        let mut meta = PhotoMetadata::default();
        meta.scene = vec!["010200".into()];
        meta.organisation_in_image_code = vec!["NO-1".into()];
        let mut form = MetadataForm::default();
        form.load_from(&meta);
        assert_eq!(form.scene_codes.value, "010200");
        form.media_topics.set_value("20000523");
        form.genres.set_value("Interview");
        let mut target = meta.clone();
        form.write_into(&mut target, false);
        assert_eq!(target.scene, meta.scene);
        assert_eq!(target.organisation_in_image_code, meta.organisation_in_image_code);
        assert_eq!(target.media_topics[0].cv_term_id, "http://cv.iptc.org/newscodes/mediatopic/20000523");
        assert_eq!(target.genres[0].cv_term_id, "http://cv.iptc.org/newscodes/genre/Interview");
    }

    #[test]
    fn review_text_joins_people_with_semicolons() {
        let mut meta = PhotoMetadata::default();
        meta.keywords = vec!["sport".into(), "football".into()];
        meta.person_shown = vec!["Støre, Jonas Gahr".into(), "Ola Nordmann".into()];
        assert_eq!(review_text(MetadataFieldId::Keywords, &meta), "sport, football");
        assert_eq!(review_text(MetadataFieldId::PersonShown, &meta), "Støre, Jonas Gahr; Ola Nordmann");
        assert_eq!(review_input(MetadataFieldId::City), InputFieldId::LocCreatedCity);
    }
}
