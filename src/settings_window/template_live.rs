//! Template Editor live helpers (SwiftUI PR #168): the right-hand live preview column that
//! applies the template being edited to an editable example photo, and the inline `{`
//! variable autocomplete popover for template text fields.

use super::*;
use crate::template_autocomplete::{
    TemplateVariableAutocompleteContext, TemplateVariableSuggestion,
    apply_template_variable_suggestion, template_variable_autocomplete_context,
    template_variable_suggestions,
};
use crate::template_preview::{
    TemplatePreviewFieldResult, TemplatePreviewOptions, TemplatePreviewSampleField,
    TemplatePreviewSampleInput, TemplatePreviewSamplePreset, evaluate_template_preview,
    template_field_supports_voice_memo,
};
use crate::templates::unrecognized_variable_tokens;
use gpui::{AnyElement, HighlightStyle, StyledText};
use std::collections::{BTreeMap, HashMap};

/// Width of the live preview column.
const PREVIEW_COLUMN_WIDTH: f32 = 300.0;
/// Visible rows in the `{` autocomplete popover (a sliding window around the highlight).
const AUTOCOMPLETE_VISIBLE_ROWS: usize = 8;

/// Preview column + autocomplete state owned by the Settings window.
pub(super) struct TemplateLiveEditorState {
    pub(super) show_preview: bool,
    preview_resolve_variables: bool,
    editing_sample: bool,
    preset: TemplatePreviewSamplePreset,
    default_initials: String,
    sample: TemplatePreviewSampleInput,
    sample_bufs: HashMap<TemplatePreviewSampleField, TextFieldBuffer>,
    autocomplete_highlight: usize,
    /// `(field, trigger byte)` of a `{` trigger dismissed with Esc.
    autocomplete_dismissed: Option<(SettingsInputId, usize)>,
}

impl TemplateLiveEditorState {
    pub(super) fn new(default_initials: &str) -> Self {
        let preset = TemplatePreviewSamplePreset::Typical;
        let mut state = Self {
            show_preview: true,
            preview_resolve_variables: true,
            editing_sample: false,
            preset,
            default_initials: default_initials.to_string(),
            sample: preset.make_input(default_initials),
            sample_bufs: HashMap::new(),
            autocomplete_highlight: 0,
            autocomplete_dismissed: None,
        };
        state.reload_sample_buffers();
        state
    }

    fn select_preset(&mut self, preset: TemplatePreviewSamplePreset) {
        self.preset = preset;
        self.sample = preset.make_input(&self.default_initials);
        self.reload_sample_buffers();
    }

    fn is_sample_modified(&self) -> bool {
        self.sample != self.preset.make_input(&self.default_initials)
    }

    fn reload_sample_buffers(&mut self) {
        self.sample_bufs = TemplatePreviewSampleField::ALL
            .into_iter()
            .map(|f| (f, TextFieldBuffer::single_line(f.value(&self.sample))))
            .collect();
    }

    pub(super) fn sample_buf_mut(
        &mut self,
        field: TemplatePreviewSampleField,
    ) -> &mut TextFieldBuffer {
        self.sample_bufs
            .entry(field)
            .or_insert_with(|| TextFieldBuffer::single_line(""))
    }

    /// Copies an edited sample buffer back into the example photo input.
    pub(super) fn commit_sample_field(&mut self, field: TemplatePreviewSampleField) {
        if let Some(buf) = self.sample_bufs.get(&field) {
            let value = buf.value.clone();
            field.set_value(&mut self.sample, &value);
        }
    }
}

/// Production field key for a template text input (drives `{voiceMemoTranscript}` filtering
/// and focused-field highlighting in the preview). `None` = no `{` autocomplete.
fn template_input_field_key(id: SettingsInputId) -> Option<&'static str> {
    Some(match id {
        SettingsInputId::TplHeadline => "headline",
        SettingsInputId::TplDescription => "description",
        SettingsInputId::TplEvent => "event",
        SettingsInputId::TplInstructions => "instructions",
        SettingsInputId::TplJobId => "job_id",
        SettingsInputId::TplAddKeyword => "keywords",
        SettingsInputId::TplAddPerson => "person_shown",
        SettingsInputId::TplCreators => "creators",
        SettingsInputId::TplCopyright => "copyright",
        SettingsInputId::TplRights => "rights_usage_terms",
        SettingsInputId::TplCredit => "credit",
        SettingsInputId::TplSource => "source",
        SettingsInputId::TplCaptionWriter => "caption_writer",
        SettingsInputId::TplCreatorJobTitle => "creator_job_title",
        SettingsInputId::TplLocCreatedSubloc => "sublocation",
        SettingsInputId::TplLocCreatedCity => "city",
        SettingsInputId::TplLocCreatedState => "state",
        SettingsInputId::TplLocCreatedCountry => "country",
        SettingsInputId::TplLocCreatedCode => "country_code",
        SettingsInputId::TplLocShownSubloc => "shown_sublocation",
        SettingsInputId::TplLocShownCity => "shown_city",
        SettingsInputId::TplLocShownState => "shown_state",
        SettingsInputId::TplLocShownCountry => "shown_country",
        SettingsInputId::TplLocShownCode => "shown_country_code",
        _ => return None,
    })
}

impl SettingsWindow {
    // -----------------------------------------------------------------------
    // `{` variable autocomplete

    fn template_autocomplete_for(
        &self,
        id: SettingsInputId,
        buf: &TextFieldBuffer,
        custom_vars: &BTreeMap<String, String>,
    ) -> Option<(
        TemplateVariableAutocompleteContext,
        Vec<TemplateVariableSuggestion>,
    )> {
        let field_key = template_input_field_key(id)?;
        if self.active_input != Some(id) {
            return None;
        }
        let ctx = template_variable_autocomplete_context(
            &buf.value,
            buf.cursor_byte(),
            buf.selected_range().is_some(),
        )?;
        if self.tpl_live.autocomplete_dismissed == Some((id, ctx.trigger_byte)) {
            return None;
        }
        let suggestions = template_variable_suggestions(
            &ctx.query,
            template_field_supports_voice_memo(field_key),
            custom_vars,
        );
        if suggestions.is_empty() {
            return None;
        }
        Some((ctx, suggestions))
    }

    fn current_template_autocomplete(
        &mut self,
        id: SettingsInputId,
        cx: &mut Context<Self>,
    ) -> Option<(
        TemplateVariableAutocompleteContext,
        Vec<TemplateVariableSuggestion>,
    )> {
        template_input_field_key(id)?;
        let custom_vars = self.app.read(cx).custom_vars.clone();
        let buf = self.buffer_mut(id)?.clone();
        self.template_autocomplete_for(id, &buf, &custom_vars)
    }

    /// Handles ↑/↓ (navigate), Return/Tab (insert) and Esc (dismiss, keeping Settings open)
    /// while the `{` autocomplete popover is visible. Returns `true` when consumed.
    pub(super) fn handle_template_autocomplete_key(
        &mut self,
        id: SettingsInputId,
        event: &KeyDownEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        let mods = &event.keystroke.modifiers;
        if mods.platform || mods.control || mods.alt || mods.function {
            return false;
        }
        let key = event.keystroke.key.as_str();
        let handled_key = match key {
            "up" | "down" | "escape" => true,
            "enter" | "tab" => !mods.shift,
            _ => false,
        };
        if !handled_key {
            return false;
        }
        let Some((ctx, suggestions)) = self.current_template_autocomplete(id, cx) else {
            return false;
        };
        let count = suggestions.len();
        let idx = self.tpl_live.autocomplete_highlight.min(count - 1);
        match key {
            "down" => self.tpl_live.autocomplete_highlight = (idx + 1) % count,
            "up" => {
                self.tpl_live.autocomplete_highlight = if idx == 0 { count - 1 } else { idx - 1 };
            }
            "escape" => {
                self.tpl_live.autocomplete_dismissed = Some((id, ctx.trigger_byte));
                self.tpl_live.autocomplete_highlight = 0;
            }
            _ => {
                let token = suggestions[idx].token.clone();
                self.apply_template_autocomplete(id, &ctx, &token, cx);
            }
        }
        cx.notify();
        true
    }

    /// After an edit or caret move: reset the highlight and forget an Esc dismissal once its
    /// `{` trigger is gone.
    pub(super) fn refresh_template_autocomplete(&mut self, id: SettingsInputId, edited: bool) {
        if template_input_field_key(id).is_none() {
            return;
        }
        let trigger = self.buffer_mut(id).and_then(|buf| {
            template_variable_autocomplete_context(
                &buf.value,
                buf.cursor_byte(),
                buf.selected_range().is_some(),
            )
            .map(|ctx| ctx.trigger_byte)
        });
        if let Some((dismissed_id, dismissed_trigger)) = self.tpl_live.autocomplete_dismissed
            && (dismissed_id != id || trigger != Some(dismissed_trigger))
        {
            self.tpl_live.autocomplete_dismissed = None;
        }
        if edited || trigger.is_none() {
            self.tpl_live.autocomplete_highlight = 0;
        }
    }

    fn apply_template_autocomplete(
        &mut self,
        id: SettingsInputId,
        ctx: &TemplateVariableAutocompleteContext,
        token: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(buf) = self.buffer_mut(id) else {
            return;
        };
        let insertion = apply_template_variable_suggestion(token, &buf.value, ctx);
        buf.replace_value_with_selection(
            insertion.text,
            insertion.selection_start,
            insertion.selection_end,
        );
        self.active_input = Some(id);
        self.tpl_live.autocomplete_highlight = 0;
        self.tpl_live.autocomplete_dismissed = None;
        if Self::is_template_field(id) {
            self.last_tpl_var_target = id;
            self.commit_template_buffers(cx);
        }
    }

    /// Template text input with the inline `{` variable autocomplete popover beneath it.
    pub(super) fn render_tpl_input(
        &self,
        id: SettingsInputId,
        buf: &TextFieldBuffer,
        placeholder: &'static str,
        multiline: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let custom_vars = self.app.read(cx).custom_vars.clone();
        let autocomplete = self.template_autocomplete_for(id, buf, &custom_vars);
        let unrecognized = if self.active_input == Some(id) {
            Vec::new()
        } else {
            unrecognized_variable_tokens(&buf.value, &custom_vars)
        };
        div()
            .w_full()
            .flex()
            .flex_col()
            .child(self.render_input(id, buf, placeholder, multiline, cx))
            .when_some(autocomplete, |col, (_, suggestions)| {
                col.child(self.render_template_autocomplete_popover(id, suggestions, cx))
            })
            .when(!unrecognized.is_empty(), |col| {
                col.child(
                    div()
                        .pt(px(2.0))
                        .text_size(px(10.0))
                        .text_color(rgb(0xf59e0b))
                        .child(tr!(
                            "⚠ Unrecognized: %@ (written as literal text)",
                            unrecognized.join(", ")
                        )),
                )
            })
            .into_any_element()
    }

    fn render_template_autocomplete_popover(
        &self,
        id: SettingsInputId,
        suggestions: Vec<TemplateVariableSuggestion>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let count = suggestions.len();
        let selected = self
            .tpl_live
            .autocomplete_highlight
            .min(count.saturating_sub(1));
        let window_start = selected
            .saturating_sub(AUTOCOMPLETE_VISIBLE_ROWS - 1)
            .min(count.saturating_sub(AUTOCOMPLETE_VISIBLE_ROWS));
        let rows: Vec<(usize, TemplateVariableSuggestion)> = suggestions
            .into_iter()
            .enumerate()
            .skip(window_start)
            .take(AUTOCOMPLETE_VISIBLE_ROWS)
            .collect();

        div()
            .mt(px(2.0))
            .p_1()
            .rounded_md()
            .bg(rgb(0x161922))
            .border_1()
            .border_color(rgb(0x36507a))
            .flex()
            .flex_col()
            .gap(px(1.0))
            .children(rows.into_iter().map(|(i, s)| {
                let is_sel = i == selected;
                let token = s.token.clone();
                div()
                    .id(ElementId::Name(SharedString::from(format!(
                        "tpl-var-ac-{id:?}-{i}"
                    ))))
                    .px_1p5()
                    .py(px(3.0))
                    .rounded_sm()
                    .bg(if is_sel { rgb(0x253858) } else { rgb(0x161922) })
                    .hover(|st| st.bg(rgb(0x2a3f63)))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .on_click(cx.listener(move |win, _, _, cx| {
                        let Some(buf) = win.buffer_mut(id) else {
                            return;
                        };
                        let Some(ctx) = template_variable_autocomplete_context(
                            &buf.value,
                            buf.cursor_byte(),
                            buf.selected_range().is_some(),
                        ) else {
                            return;
                        };
                        win.apply_template_autocomplete(id, &ctx, &token, cx);
                        cx.notify();
                    }))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(rgb(0x93c5fd))
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .child(s.token.clone()),
                            )
                            .child(
                                div()
                                    .text_size(px(10.0))
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .child(if s.example.is_empty() {
                                        s.label.clone()
                                    } else {
                                        format!("{} — {}", s.label, s.example)
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(9.5))
                            .text_color(rgb(TEXT_MUTED))
                            .child(s.category.clone()),
                    )
            }))
            .child(
                div()
                    .pt(px(2.0))
                    .px_1()
                    .border_t_1()
                    .border_color(rgb(0x272d3d))
                    .flex()
                    .justify_between()
                    .text_size(px(9.0))
                    .text_color(rgb(TEXT_MUTED))
                    .child(tr!("↑↓ Navigate · ↩/⇥ Insert · Esc Dismiss"))
                    .child(format!("{count}")),
            )
    }

    // -----------------------------------------------------------------------
    // Live preview column

    /// Small Hide/Show Preview toggle for the Template Editor header.
    pub(super) fn render_template_preview_toggle(
        &self,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let shown = self.tpl_live.show_preview;
        div()
            .id("tpl-ed-toggle-preview")
            .px_2p5()
            .py_1()
            .rounded_md()
            .bg(rgb(BG_CARD))
            .border_1()
            .border_color(rgb(BORDER_HAIRLINE))
            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
            .text_xs()
            .text_color(rgb(TEXT_PRIMARY))
            .cursor_pointer()
            .on_click(cx.listener(|win, _, _, cx| {
                win.tpl_live.show_preview = !win.tpl_live.show_preview;
                if !win.tpl_live.show_preview
                    && matches!(win.active_input, Some(SettingsInputId::TplSample(_)))
                {
                    win.active_input = None;
                }
                cx.notify();
            }))
            .child(if shown {
                tr!("Hide Preview")
            } else {
                tr!("Show Preview")
            })
    }

    /// Right-hand live preview column: applies `tpl` to the example photo with production
    /// semantics and the user's real Variable Settings.
    pub(super) fn render_template_preview_column(
        &self,
        tpl: &MetadataTemplate,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (affixes, person_titles, separators, custom_vars) = {
            let a = self.app.read(cx);
            (
                a.variable_affix_rules.clone(),
                a.structured_person_shown.person_titles_map(),
                a.variable_list_separators.clone(),
                a.custom_vars.clone(),
            )
        };
        let live = &self.tpl_live;
        let resolve = tpl.process_instantly || live.preview_resolve_variables;
        let results = evaluate_template_preview(
            tpl,
            &live.sample,
            &TemplatePreviewOptions {
                resolve_variables: resolve,
                global_affixes: &affixes,
                person_titles: &person_titles,
                list_separators: &separators,
                custom_vars: &custom_vars,
            },
        );
        let focused_key = self.active_input.and_then(template_input_field_key);
        let process_instantly = tpl.process_instantly;
        let editing = live.editing_sample;
        let modified = live.is_sample_modified();
        let active_preset = live.preset;

        div()
            .w(px(PREVIEW_COLUMN_WIDTH))
            .flex_shrink_0()
            .rounded_lg()
            .bg(rgb(BG_GROUP))
            .border_1()
            .border_color(rgb(BORDER_HAIRLINE))
            .p_2p5()
            .flex()
            .flex_col()
            .gap_2()
            // Header
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(icons::icon(icons::EYE, 12.0, TEXT_SECONDARY))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .child(tr!("Preview")),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(9.5))
                            .text_color(rgb(TEXT_MUTED))
                            .child(tr!("Per-field Replace / Append / Keep")),
                    ),
            )
            .when(!process_instantly, |col| {
                let checked = live.preview_resolve_variables;
                col.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .id("tpl-preview-resolve")
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .cursor_pointer()
                                .on_click(cx.listener(|win, _, _, cx| {
                                    win.tpl_live.preview_resolve_variables =
                                        !win.tpl_live.preview_resolve_variables;
                                    cx.notify();
                                }))
                                .child(
                                    div()
                                        .size(px(12.0))
                                        .rounded_sm()
                                        .border_1()
                                        .border_color(rgb(if checked {
                                            ACCENT_BLUE
                                        } else {
                                            BORDER_STRONG
                                        }))
                                        .bg(rgb(if checked { ACCENT_BLUE } else { BG_INPUT }))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .when(checked, |c| {
                                            c.child(icons::icon(icons::CHECK, 9.0, 0xffffff))
                                        }),
                                )
                                .child(
                                    div()
                                        .text_size(px(10.5))
                                        .text_color(rgb(TEXT_SECONDARY))
                                        .child(tr!("Preview resolved variables")),
                                ),
                        )
                        .child(
                            div()
                                .text_size(px(9.5))
                                .text_color(rgb(TEXT_MUTED))
                                .child(tr!("Runs on Process Variables")),
                        ),
                )
            })
            // Example photo presets & sample input toggle
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .child(tr!("Example")),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .when(modified, |r| {
                                        r.child(
                                            div()
                                                .id("tpl-preview-reset")
                                                .text_size(px(10.5))
                                                .text_color(rgb(TEXT_MUTED))
                                                .cursor_pointer()
                                                .hover(|s| s.text_color(rgb(TEXT_PRIMARY)))
                                                .on_click(cx.listener(|win, _, _, cx| {
                                                    let preset = win.tpl_live.preset;
                                                    win.tpl_live.select_preset(preset);
                                                    cx.notify();
                                                }))
                                                .child(tr!("Reset")),
                                        )
                                    })
                                    .child(
                                        div()
                                            .id("tpl-preview-edit-input")
                                            .text_size(px(10.5))
                                            .text_color(rgb(0x93c5fd))
                                            .cursor_pointer()
                                            .on_click(cx.listener(|win, _, _, cx| {
                                                win.tpl_live.editing_sample =
                                                    !win.tpl_live.editing_sample;
                                                if !win.tpl_live.editing_sample
                                                    && matches!(
                                                        win.active_input,
                                                        Some(SettingsInputId::TplSample(_))
                                                    )
                                                {
                                                    win.active_input = None;
                                                }
                                                cx.notify();
                                            }))
                                            .child(if editing {
                                                format!("{} ▴", tr!("Hide Input"))
                                            } else {
                                                format!("{} ▾", tr!("Edit Input"))
                                            }),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_1()
                            .children(TemplatePreviewSamplePreset::ALL.into_iter().map(|p| {
                                let is_active = p == active_preset;
                                div()
                                    .id(ElementId::Name(SharedString::from(format!(
                                        "tpl-preview-preset-{p:?}"
                                    ))))
                                    .px_2()
                                    .py(px(2.0))
                                    .rounded_md()
                                    .bg(rgb(if is_active { ACCENT_BLUE_DIM } else { BG_CARD }))
                                    .border_1()
                                    .border_color(rgb(if is_active {
                                        ACCENT_BLUE
                                    } else {
                                        BORDER_HAIRLINE
                                    }))
                                    .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                    .text_size(px(10.5))
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |win, _, _, cx| {
                                        win.tpl_live.select_preset(p);
                                        if matches!(
                                            win.active_input,
                                            Some(SettingsInputId::TplSample(_))
                                        ) {
                                            win.active_input = None;
                                        }
                                        cx.notify();
                                    }))
                                    .child(p.display_name())
                            })),
                    )
                    .child(
                        div()
                            .text_size(px(10.0))
                            .text_color(rgb(TEXT_MUTED))
                            .child(if editing {
                                active_preset.short_description().to_string()
                            } else {
                                live.sample.compact_summary()
                            }),
                    ),
            )
            .when(editing, |col| col.child(self.render_template_sample_editor(cx)))
            .child(Self::hairline())
            .child(if results.is_empty() {
                div()
                    .py_4()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(rgb(TEXT_SECONDARY))
                            .child(tr!("No fields yet")),
                    )
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(rgb(TEXT_MUTED))
                            .child(
                                tr!("Add fields on the left to preview how this template formats an example photo."),
                            ),
                    )
                    .into_any_element()
            } else {
                div()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .children(results.into_iter().map(|r| {
                        let focused = focused_key == Some(r.field_key);
                        Self::render_template_preview_card(r, focused, resolve)
                    }))
                    .into_any_element()
            })
            .into_any_element()
    }

    fn render_template_sample_editor(&self, cx: &mut Context<Self>) -> impl IntoElement {
        use TemplatePreviewSampleField as F;
        let rows: [&[(F, Option<f32>)]; 9] = [
            &[
                (F::Filename, None),
                (F::Initials, Some(52.0)),
                (F::Sequence, Some(44.0)),
            ],
            &[(F::PersonShown, None)],
            &[(F::Keywords, None)],
            &[(F::City, None), (F::Country, None)],
            &[(F::Sublocation, None), (F::Event, None)],
            &[(F::DateCreated, None), (F::CaptureDate, None)],
            &[(F::Headline, None)],
            &[(F::Description, None)],
            &[(F::VoiceMemo, None), (F::Number, Some(52.0))],
        ];
        let has_gps = self.tpl_live.sample.has_gps;
        div()
            .p_2()
            .rounded_md()
            .bg(rgb(BG_CARD))
            .border_1()
            .border_color(rgb(BORDER_HAIRLINE))
            .flex()
            .flex_col()
            .gap_1p5()
            .children(rows.into_iter().map(|row| {
                div()
                    .flex()
                    .gap_1p5()
                    .children(row.iter().map(|&(field, width)| {
                        let buf = self
                            .tpl_live
                            .sample_bufs
                            .get(&field)
                            .cloned()
                            .unwrap_or_else(|| TextFieldBuffer::single_line(""));
                        let cell = div()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .text_size(px(9.5))
                                    .text_color(rgb(TEXT_MUTED))
                                    .child(field.label()),
                            )
                            .child(self.render_input(
                                SettingsInputId::TplSample(field),
                                &buf,
                                field.placeholder(),
                                false,
                                cx,
                            ));
                        match width {
                            Some(w) => cell.w(px(w)).flex_shrink_0(),
                            None => cell.flex_1(),
                        }
                    }))
            }))
            .child(
                div()
                    .id("tpl-preview-gps")
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .cursor_pointer()
                    .on_click(cx.listener(|win, _, _, cx| {
                        win.tpl_live.sample.has_gps = !win.tpl_live.sample.has_gps;
                        cx.notify();
                    }))
                    .child(
                        div()
                            .size(px(12.0))
                            .rounded_sm()
                            .border_1()
                            .border_color(rgb(if has_gps { ACCENT_BLUE } else { BORDER_STRONG }))
                            .bg(rgb(if has_gps { ACCENT_BLUE } else { BG_INPUT }))
                            .flex()
                            .items_center()
                            .justify_center()
                            .when(has_gps, |c| {
                                c.child(icons::icon(icons::CHECK, 9.0, 0xffffff))
                            }),
                    )
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(rgb(TEXT_SECONDARY))
                            .child(tr!("Has GPS coordinates")),
                    ),
            )
    }

    fn render_template_preview_card(
        r: TemplatePreviewFieldResult,
        focused: bool,
        resolve: bool,
    ) -> impl IntoElement {
        let status: Option<(&'static str, u32, u32)> = if r.kept_existing {
            Some((tr!("Kept existing"), TEXT_SECONDARY, 0x2a2d36))
        } else if r.was_cleared() {
            Some((tr!("Cleared"), 0xfb923c, 0x3a2716))
        } else if r.appended {
            Some((tr!("Appended"), 0x93c5fd, 0x1b2d4a))
        } else if r.uses_custom_affixes {
            Some((tr!("Custom affixes"), 0x93c5fd, 0x1b2d4a))
        } else {
            None
        };
        let empty_tokens = if resolve && !r.kept_existing {
            r.empty_variable_tokens()
        } else {
            Vec::new()
        };
        let empty_note = (!empty_tokens.is_empty()).then(|| {
            if r.is_affix_field() {
                tr!(
                    "Empty in sample: %@ (conditional prefix/suffix omitted)",
                    empty_tokens.join(", ")
                )
            } else {
                tr!("Empty in sample: %@", empty_tokens.join(", "))
            }
        });
        let show_before = !r.before_text.trim().is_empty()
            && (r.was_cleared() || (r.appended && !r.is_unchanged()));
        let highlights: Vec<(std::ops::Range<usize>, HighlightStyle)> =
            if resolve && !r.kept_existing {
                r.highlight_ranges()
                    .into_iter()
                    .map(|range| {
                        (
                            range,
                            HighlightStyle {
                                background_color: Some(gpui::rgba(0x3b82f640).into()),
                                ..Default::default()
                            },
                        )
                    })
                    .collect()
            } else {
                Vec::new()
            };
        let voice_warning = r.has_incompatible_voice_memo_token;
        let unrecognized = r.unrecognized_tokens.clone();

        div()
            .p_2()
            .rounded_md()
            .bg(rgb(BG_CARD))
            .border_1()
            .border_color(rgb(if focused {
                ACCENT_BLUE
            } else {
                BORDER_HAIRLINE
            }))
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(
                        div()
                            .text_size(px(10.5))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(if focused { 0x93c5fd } else { TEXT_SECONDARY }))
                            .child(r.label),
                    )
                    .when_some(status, |row, (title, fg, bg)| {
                        row.child(
                            div()
                                .px_1p5()
                                .rounded_full()
                                .bg(rgb(bg))
                                .text_size(px(9.5))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(rgb(fg))
                                .child(title),
                        )
                    }),
            )
            .child(if r.resolved_text.is_empty() {
                div()
                    .text_xs()
                    .italic()
                    .text_color(rgb(TEXT_MUTED))
                    .child(tr!("Empty"))
                    .into_any_element()
            } else {
                div()
                    .text_xs()
                    .text_color(rgb(if r.kept_existing {
                        TEXT_SECONDARY
                    } else {
                        TEXT_PRIMARY
                    }))
                    .child(StyledText::new(r.resolved_text.clone()).with_highlights(highlights))
                    .into_any_element()
            })
            .when_some(empty_note, |col, note| {
                col.child(
                    div()
                        .text_size(px(10.0))
                        .text_color(rgb(TEXT_MUTED))
                        .child(note),
                )
            })
            .when(show_before, |col| {
                col.child(
                    div()
                        .flex()
                        .gap_1()
                        .text_size(px(10.0))
                        .text_color(rgb(TEXT_MUTED))
                        .child(
                            div()
                                .flex_shrink_0()
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .child(tr!("Before:")),
                        )
                        .child(div().min_w_0().child(r.before_text.clone())),
                )
            })
            .when(voice_warning, |col| {
                col.child(div().text_size(px(10.0)).text_color(rgb(0xf87171)).child(
                    tr!("⚠ Voice-memo transcript only works in Headline, Description and Instructions"),
                ))
            })
            .when(!voice_warning && !unrecognized.is_empty(), |col| {
                col.child(
                    div()
                        .text_size(px(10.0))
                        .text_color(rgb(0xf59e0b))
                        .child(tr!(
                            "⚠ Unrecognized: %@ (written as literal text)",
                            unrecognized.join(", ")
                        )),
                )
            })
    }
}
