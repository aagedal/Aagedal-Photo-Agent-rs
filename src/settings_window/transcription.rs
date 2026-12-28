//! Settings → "Transcription & AI" and "Codecs, C2PA & Sync" tabs covering:
//! - FFmpeg Whisper + Silero VAD transcription configuration & live toolchain probe
//! - VLM Auto Draft Advisor & Local AI Description Assistant endpoint settings
//! - On-demand Vision ONNX model status (SAM2 / Jersey OCR / Clothing ReID)
//! - Cryptographic C2PA signing, PKCS#12 `.p12`/`.pfx` import, and cert chain validation
//! - Export codecs (AVIF / JPEG XL) & Adobe DNG Converter fallback
//! - Cross-device Preferences, Templates, Teams, Keywords & Shortcuts sync

use super::*;
use crate::ai_assist::{DescriptionStyle, VlmProviderKind, save_vlm_settings};
use crate::ai_masking::{
    AI_MASK_MODEL_SPECS, AiMaskModelKind, AiMaskModelStatus, VisionModelStatus,
};
use crate::c2pa_signing::{
    C2paSigningAlg, c2pa_credentials_dir, import_pkcs12_credential, probe_c2pa_toolchain,
    save_c2pa_settings, validate_certificate_chain,
};
use crate::device_sync::{SyncConflictPolicy, run_device_sync, save_device_sync_settings};
use crate::dng_converter::{is_dng_converter_available, save_dng_converter_settings};
use crate::voice_memo::{probe_ffmpeg_whisper, save_transcription_settings};

impl SettingsWindow {
    fn render_text_input(
        &self,
        id: SettingsInputId,
        label: &'static str,
        placeholder: &'static str,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let buf = match id {
            SettingsInputId::TxFfmpegPath => &self.tx_ffmpeg_buf,
            SettingsInputId::TxWhisperModel => &self.tx_whisper_model_buf,
            SettingsInputId::TxVadModel => &self.tx_vad_model_buf,
            SettingsInputId::VlmEndpointUrl => &self.vlm_endpoint_buf,
            SettingsInputId::VlmModelName => &self.vlm_model_buf,
            SettingsInputId::VlmApiKey => &self.vlm_apikey_buf,
            SettingsInputId::C2paToolPath => &self.c2pa_tool_buf,
            SettingsInputId::C2paAuthor => &self.c2pa_author_buf,
            SettingsInputId::C2paTsaUrl => &self.c2pa_tsa_buf,
            SettingsInputId::C2paP12Passphrase => &self.c2pa_p12_pass_buf,
            SettingsInputId::DngConverterPath => &self.dng_path_buf,
            SettingsInputId::SyncFolderPath => &self.sync_folder_buf,
            _ => &self.tx_ffmpeg_buf,
        };
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .text_size(px(11.0))
                    .text_color(rgb(TEXT_SECONDARY))
                    .child(label),
            )
            .child(self.render_input(id, buf, placeholder, false, cx))
    }

    pub(super) fn commit_transcription_and_tools_buffers(&mut self) {
        self.tx_settings.ffmpeg_path = self.tx_ffmpeg_buf.value.trim().to_string();
        self.tx_settings.whisper_model_path = self.tx_whisper_model_buf.value.trim().to_string();
        self.tx_settings.silero_vad_model_path = self.tx_vad_model_buf.value.trim().to_string();
        self.tx_settings.language = self.tx_language_buf.value.trim().to_string();

        self.vlm_settings.endpoint_url = self.vlm_endpoint_buf.value.trim().to_string();
        self.vlm_settings.model_name = self.vlm_model_buf.value.trim().to_string();
        self.vlm_settings.api_key = self.vlm_apikey_buf.value.trim().to_string();

        self.c2pa_settings.c2patool_path = self.c2pa_tool_buf.value.trim().to_string();
        self.c2pa_settings.author_name = self.c2pa_author_buf.value.trim().to_string();
        self.c2pa_settings.tsa_url = self.c2pa_tsa_buf.value.trim().to_string();

        self.dng_settings.converter_path = self.dng_path_buf.value.trim().to_string();
        self.sync_settings.sync_folder = self.sync_folder_buf.value.trim().to_string();
    }

    pub(super) fn render_transcription_tab(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let probe = probe_ffmpeg_whisper(&self.tx_settings);
        let vision = VisionModelStatus::probe();
        let ai_models = AiMaskModelStatus::probe();
        let (downloading_ai_models, ai_dl_status) = {
            let a = self.app.read(cx);
            (
                a.is_downloading_ai_mask_models,
                a.ai_mask_model_download_status.clone(),
            )
        };
        let vad_on = self.tx_settings.enable_silero_vad;
        let cur_lang = self.tx_settings.language.clone();
        let cur_provider = self.vlm_settings.provider;
        let cur_style = self.vlm_settings.description_style;
        let auto_draft_vlm = self.vlm_settings.auto_draft_advisor_enabled;

        let badge = |ok: bool, label: &str| {
            div()
                .px_2()
                .py(px(2.0))
                .rounded_sm()
                .bg(if ok { rgb(0x163222) } else { rgb(0x2a2420) })
                .border_1()
                .border_color(if ok { rgb(ACCENT_GREEN) } else { rgb(0x6b4f2a) })
                .text_size(px(10.0))
                .text_color(if ok { rgb(0x86efac) } else { rgb(0xfdba74) })
                .child(format!("{} {label}", if ok { "✓" } else { "•" }))
        };

        div()
            .flex()
            .flex_col()
            .gap_5()
            // 1. FFmpeg Whisper + Silero VAD
            .child(
                div()
                    .p_4()
                    .rounded_lg()
                    .bg(rgb(BG_GROUP))
                    .border_1()
                    .border_color(rgb(BORDER_HAIRLINE))
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .child("Voice Memo Transcription (FFmpeg Whisper + Silero VAD)"),
                            )
                            .child(
                                div()
                                    .id("btn-tx-save")
                                    .px_2p5()
                                    .py_1()
                                    .rounded_sm()
                                    .bg(rgb(ACCENT_BLUE))
                                    .text_xs()
                                    .text_color(rgb(0xffffff))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|win, _, _, cx| {
                                        win.commit_transcription_and_tools_buffers();
                                        match save_transcription_settings(&win.tx_settings) {
                                            Ok(()) => win.set_banner(
                                                true,
                                                "Saved FFmpeg Whisper & Silero VAD settings",
                                            ),
                                            Err(e) => win.set_banner(false, format!("Save failed: {e}")),
                                        }
                                        cx.notify();
                                    }))
                                    .child("Save Settings"),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_1p5()
                            .child(badge(probe.ffmpeg_found, "FFmpeg Binary"))
                            .child(badge(probe.has_whisper_filter, "FFmpeg whisper filter"))
                            .child(badge(probe.whisper_model_exists, "Whisper GGML Model"))
                            .child(badge(probe.silero_vad_exists, "Silero VAD Model")),
                    )
                    .child(self.render_text_input(
                        SettingsInputId::TxFfmpegPath,
                        "FFmpeg Binary Path",
                        "/opt/homebrew/bin/ffmpeg",
                        cx,
                    ))
                    .child(self.render_text_input(
                        SettingsInputId::TxWhisperModel,
                        "Whisper GGML Model Path (.bin)",
                        "~/.config/aagedal-photo-agent/models/ggml-base.bin",
                        cx,
                    ))
                    .child(
                        div()
                            .p_2()
                            .rounded_md()
                            .bg(rgb(0x161b24))
                            .border_1()
                            .border_color(rgb(0x273549))
                            .flex()
                            .flex_col()
                            .gap_1p5()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .text_size(px(10.5))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(rgb(0x93c5fd))
                                            .child(format!(
                                                "Shared Whisper Models (Read-Only Discovery · {} found)",
                                                self.discovered_whisper_models.len()
                                            )),
                                    )
                                    .child(
                                        div()
                                            .id("btn-rescan-whisper-models")
                                            .px_2()
                                            .py(px(1.5))
                                            .rounded_sm()
                                            .bg(rgb(BG_CARD))
                                            .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                            .text_size(px(10.0))
                                            .text_color(rgb(TEXT_SECONDARY))
                                            .cursor_pointer()
                                            .on_click(cx.listener(|win, _, _, cx| {
                                                win.discovered_whisper_models =
                                                    crate::voice_memo::discover_shared_whisper_models();
                                                win.discovered_desc_models =
                                                    crate::ai_assist::discover_shared_description_models();
                                                win.set_banner(
                                                    true,
                                                    format!(
                                                        "Found {} Whisper and {} GGUF/MLX local models",
                                                        win.discovered_whisper_models.len(),
                                                        win.discovered_desc_models.len()
                                                    ),
                                                );
                                                cx.notify();
                                            }))
                                            .child("Rescan"),
                                    ),
                            )
                            .when(self.discovered_whisper_models.is_empty(), |box_el| {
                                box_el.child(
                                    div()
                                        .text_size(px(10.0))
                                        .text_color(rgb(TEXT_MUTED))
                                        .child("Scans Aagedal Media Converter, Aagedal Agent Superviser, Handy, Hugging Face, Unsloth Studio & whisper.cpp without copying or modifying files."),
                                )
                            })
                            .children(self.discovered_whisper_models.iter().take(6).enumerate().map(
                                |(mi, m)| {
                                    let p_str = m.path.to_string_lossy().to_string();
                                    let title = m.display_title();
                                    let active = self.tx_whisper_model_buf.value.trim() == p_str;
                                    div()
                                        .px_2()
                                        .py(px(3.0))
                                        .rounded_sm()
                                        .bg(if active { rgb(0x1b2d4a) } else { rgb(BG_CARD) })
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap_2()
                                        .child(
                                            div()
                                                .text_size(px(10.5))
                                                .text_color(rgb(TEXT_PRIMARY))
                                                .child(title),
                                        )
                                        .child(
                                            div()
                                                .id(ElementId::Name(SharedString::from(format!(
                                                    "use-whisper-model-{mi}"
                                                ))))
                                                .px_2()
                                                .py(px(1.5))
                                                .rounded_sm()
                                                .bg(if active {
                                                    rgb(ACCENT_GREEN)
                                                } else {
                                                    rgb(ACCENT_BLUE)
                                                })
                                                .text_size(px(10.0))
                                                .text_color(rgb(0xffffff))
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |win, _, _, cx| {
                                                    win.tx_whisper_model_buf.set_value(p_str.clone());
                                                    win.tx_settings.whisper_model_path = p_str.clone();
                                                    let _ = save_transcription_settings(&win.tx_settings);
                                                    win.app.update(cx, |a, cx| {
                                                        a.whisper_model_path = p_str.clone();
                                                        a.save_workspace_settings();
                                                        cx.notify();
                                                    });
                                                    win.set_banner(true, "Selected shared Whisper model");
                                                    cx.notify();
                                                }))
                                                .child(if active { "Active" } else { "Use" }),
                                        )
                                },
                            )),
                    )
                    .child(self.render_text_input(
                        SettingsInputId::TxVadModel,
                        "Silero VAD Model Path (.bin)",
                        "~/.config/aagedal-photo-agent/models/ggml-silero-v5.1.2.bin",
                        cx,
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .id("btn-tx-toggle-vad")
                                    .px_2p5()
                                    .py_1()
                                    .rounded_sm()
                                    .bg(if vad_on { rgb(0x1f364d) } else { rgb(BG_CARD) })
                                    .border_1()
                                    .border_color(if vad_on {
                                        rgb(ACCENT_BLUE)
                                    } else {
                                        rgb(BORDER_HAIRLINE)
                                    })
                                    .text_xs()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|win, _, _, cx| {
                                        win.tx_settings.enable_silero_vad =
                                            !win.tx_settings.enable_silero_vad;
                                        let _ = save_transcription_settings(&win.tx_settings);
                                        cx.notify();
                                    }))
                                    .child(if vad_on {
                                        "✓ Silero VAD Enabled (skip silence)"
                                    } else {
                                        "Enable Silero VAD"
                                    }),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_size(px(10.5))
                                            .text_color(rgb(TEXT_MUTED))
                                            .child("Language:"),
                                    )
                                    .children(["auto", "en", "no", "sv", "da", "de", "fr"].into_iter().map(
                                        |lang| {
                                            let active = cur_lang.eq_ignore_ascii_case(lang);
                                            div()
                                                .id(ElementId::Name(SharedString::from(format!(
                                                    "tx-lang-{lang}"
                                                ))))
                                                .px_2()
                                                .py(px(2.0))
                                                .rounded_sm()
                                                .bg(if active {
                                                    rgb(ACCENT_BLUE)
                                                } else {
                                                    rgb(BG_CARD)
                                                })
                                                .text_size(px(10.5))
                                                .text_color(rgb(0xffffff))
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |win, _, _, cx| {
                                                    win.tx_settings.language = lang.to_string();
                                                    win.tx_language_buf.set_value(lang);
                                                    let _ = save_transcription_settings(&win.tx_settings);
                                                    cx.notify();
                                                }))
                                                .child(lang)
                                        },
                                    )),
                            ),
                    ),
            )
            // 2. Local / Remote VLM Assistants (Auto Draft Advisor & Description Assistant)
            .child(
                div()
                    .p_4()
                    .rounded_lg()
                    .bg(rgb(BG_GROUP))
                    .border_1()
                    .border_color(rgb(BORDER_HAIRLINE))
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .child("VLM Assistants (Auto Draft Advisor & Description Assistant)"),
                            )
                            .child(
                                div()
                                    .id("btn-vlm-save")
                                    .px_2p5()
                                    .py_1()
                                    .rounded_sm()
                                    .bg(rgb(ACCENT_BLUE))
                                    .text_xs()
                                    .text_color(rgb(0xffffff))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|win, _, _, cx| {
                                        win.commit_transcription_and_tools_buffers();
                                        match save_vlm_settings(&win.vlm_settings) {
                                            Ok(()) => win.set_banner(true, "Saved VLM Assistant settings"),
                                            Err(e) => win.set_banner(false, format!("Save failed: {e}")),
                                        }
                                        cx.notify();
                                    }))
                                    .child("Save VLM"),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .children(VlmProviderKind::ALL.into_iter().map(|pk| {
                                let active = cur_provider == pk;
                                div()
                                    .id(ElementId::Name(SharedString::from(format!(
                                        "vlm-prov-{pk:?}"
                                    ))))
                                    .px_2p5()
                                    .py_1()
                                    .rounded_sm()
                                    .bg(if active { rgb(ACCENT_BLUE) } else { rgb(BG_CARD) })
                                    .text_xs()
                                    .text_color(rgb(0xffffff))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |win, _, _, cx| {
                                        win.vlm_settings.provider = pk;
                                        if pk == VlmProviderKind::OllamaNative
                                            && win.vlm_endpoint_buf.value.contains("/v1/chat")
                                        {
                                            win.vlm_endpoint_buf
                                                .set_value("http://127.0.0.1:11434/api/chat");
                                            win.vlm_settings.endpoint_url =
                                                win.vlm_endpoint_buf.value.clone();
                                        } else if pk == VlmProviderKind::OpenAiCompatible
                                            && win.vlm_endpoint_buf.value.contains("/api/chat")
                                        {
                                            win.vlm_endpoint_buf.set_value(
                                                "http://127.0.0.1:11434/v1/chat/completions",
                                            );
                                            win.vlm_settings.endpoint_url =
                                                win.vlm_endpoint_buf.value.clone();
                                        }
                                        let _ = save_vlm_settings(&win.vlm_settings);
                                        cx.notify();
                                    }))
                                    .child(pk.short_label())
                            }))
                            .child(
                                div()
                                    .id("btn-vlm-autodraft-toggle")
                                    .ml_2()
                                    .px_2p5()
                                    .py_1()
                                    .rounded_sm()
                                    .bg(if auto_draft_vlm { rgb(0x1f364d) } else { rgb(BG_CARD) })
                                    .border_1()
                                    .border_color(if auto_draft_vlm {
                                        rgb(ACCENT_BLUE)
                                    } else {
                                        rgb(BORDER_HAIRLINE)
                                    })
                                    .text_xs()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|win, _, _, cx| {
                                        win.vlm_settings.auto_draft_advisor_enabled =
                                            !win.vlm_settings.auto_draft_advisor_enabled;
                                        let _ = save_vlm_settings(&win.vlm_settings);
                                        cx.notify();
                                    }))
                                    .child(if auto_draft_vlm {
                                        "✓ Auto Draft VLM Advisor Enabled"
                                    } else {
                                        "Enable Auto Draft VLM Advisor"
                                    }),
                            ),
                    )
                    .child(self.render_text_input(
                        SettingsInputId::VlmEndpointUrl,
                        "Endpoint URL (Ollama / LM Studio / llama.cpp / OpenAI)",
                        "http://127.0.0.1:11434/v1/chat/completions",
                        cx,
                    ))
                    .child(self.render_text_input(
                        SettingsInputId::VlmModelName,
                        "Vision Model Name",
                        "qwen2.5vl:7b",
                        cx,
                    ))
                    .child(self.render_text_input(
                        SettingsInputId::VlmApiKey,
                        "API Key (optional for local Ollama / LM Studio)",
                        "Leave empty for local endpoints",
                        cx,
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_1p5()
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .text_color(rgb(TEXT_MUTED))
                                    .child("Default Caption Style:"),
                            )
                            .children(DescriptionStyle::ALL.into_iter().map(|st| {
                                let active = cur_style == st;
                                div()
                                    .id(ElementId::Name(SharedString::from(format!(
                                        "vlm-style-{st:?}"
                                    ))))
                                    .px_2()
                                    .py(px(2.5))
                                    .rounded_sm()
                                    .bg(if active { rgb(ACCENT_BLUE) } else { rgb(BG_CARD) })
                                    .text_size(px(10.5))
                                    .text_color(rgb(0xffffff))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |win, _, _, cx| {
                                        win.vlm_settings.description_style = st;
                                        let _ = save_vlm_settings(&win.vlm_settings);
                                        cx.notify();
                                    }))
                                    .child(st.label())
                            })),
                    )
                    // Modern Recommended Description Models & Read-Only Sibling Discovery (PR #165)
                    .child(
                        div()
                            .p_2()
                            .rounded_md()
                            .bg(rgb(0x161b24))
                            .border_1()
                            .border_color(rgb(0x273549))
                            .flex()
                            .flex_col()
                            .gap_1p5()
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(rgb(0x93c5fd))
                                    .child("Recommended Local Description Models (GGUF)"),
                            )
                            .children(
                                crate::ai_assist::RECOMMENDED_DESCRIPTION_MODELS
                                    .iter()
                                    .enumerate()
                                    .map(|(ri, rec)| {
                                        let repo_use = rec.repo.to_string();
                                        div()
                                            .px_2()
                                            .py(px(3.0))
                                            .rounded_sm()
                                            .bg(rgb(BG_CARD))
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .gap_2()
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_col()
                                                    .child(
                                                        div()
                                                            .text_size(px(10.5))
                                                            .font_weight(gpui::FontWeight::MEDIUM)
                                                            .text_color(rgb(TEXT_PRIMARY))
                                                            .child(format!(
                                                                "{} ({} GB RAM)",
                                                                rec.title, rec.recommended_ram_gb
                                                            )),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(9.5))
                                                            .text_color(rgb(TEXT_MUTED))
                                                            .child(format!("{} — {}", rec.repo, rec.purpose)),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .id(ElementId::Name(SharedString::from(format!(
                                                        "rec-desc-model-{ri}"
                                                    ))))
                                                    .px_2()
                                                    .py(px(1.5))
                                                    .rounded_sm()
                                                    .bg(rgb(0x253858))
                                                    .hover(|s| s.bg(rgb(ACCENT_BLUE)))
                                                    .text_size(px(10.0))
                                                    .text_color(rgb(0xffffff))
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(move |win, _, _, cx| {
                                                        win.vlm_model_buf.set_value(repo_use.clone());
                                                        win.vlm_settings.model_name = repo_use.clone();
                                                        let _ = save_vlm_settings(&win.vlm_settings);
                                                        win.set_banner(
                                                            true,
                                                            format!("Selected model {repo_use}"),
                                                        );
                                                        cx.notify();
                                                    }))
                                                    .child("Use"),
                                            )
                                    }),
                            )
                            .when(!self.discovered_desc_models.is_empty(), |box_el| {
                                box_el
                                    .child(
                                        div()
                                            .mt_1()
                                            .text_size(px(10.5))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(rgb(0x86efac))
                                            .child(format!(
                                                "Discovered Local GGUF / MLX Models ({})",
                                                self.discovered_desc_models.len()
                                            )),
                                    )
                                    .children(self.discovered_desc_models.iter().take(6).enumerate().map(
                                        |(di, m)| {
                                            let use_name = m.name.clone();
                                            let title = m.display_title();
                                            div()
                                                .px_2()
                                                .py(px(2.5))
                                                .rounded_sm()
                                                .bg(rgb(0x1a2622))
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .gap_2()
                                                .child(
                                                    div()
                                                        .text_size(px(10.0))
                                                        .text_color(rgb(TEXT_PRIMARY))
                                                        .child(title),
                                                )
                                                .child(
                                                    div()
                                                        .id(ElementId::Name(SharedString::from(format!(
                                                            "use-disc-desc-{di}"
                                                        ))))
                                                        .px_2()
                                                        .py(px(1.5))
                                                        .rounded_sm()
                                                        .bg(rgb(ACCENT_BLUE))
                                                        .text_size(px(9.5))
                                                        .text_color(rgb(0xffffff))
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(move |win, _, _, cx| {
                                                            win.vlm_model_buf
                                                                .set_value(use_name.clone());
                                                            win.vlm_settings.model_name =
                                                                use_name.clone();
                                                            let _ = save_vlm_settings(
                                                                &win.vlm_settings,
                                                            );
                                                            win.set_banner(
                                                                true,
                                                                format!(
                                                                    "Using discovered model {use_name}"
                                                                ),
                                                            );
                                                            cx.notify();
                                                        }))
                                                        .child("Use"),
                                                )
                                        },
                                    ))
                            }),
                    ),
            )
            // 3. On-Demand ONNX Vision Models
            .child(
                div()
                    .p_4()
                    .rounded_lg()
                    .bg(rgb(BG_GROUP))
                    .border_1()
                    .border_color(rgb(BORDER_HAIRLINE))
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .child("AI Masking Models (ONNX Runtime · SHA-256 Verified)"),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(10.5))
                                            .text_color(rgb(TEXT_MUTED))
                                            .child(
                                                "Optional open-license models (MIT / Apache-2.0) downloaded on demand for Develop AI masks. Runs 100% locally via ONNX Runtime.",
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .when(downloading_ai_models, |row| {
                                        row.child(
                                            div()
                                                .id("ai-mask-models-cancel")
                                                .px_2p5()
                                                .py(px(4.0))
                                                .rounded_sm()
                                                .bg(rgb(0x4a2026))
                                                .text_size(px(11.0))
                                                .text_color(rgb(0xfca5a5))
                                                .cursor_pointer()
                                                .on_click(cx.listener(|win, _, _, cx| {
                                                    win.app.update(cx, |a, cx| {
                                                        a.cancel_ai_mask_model_download(cx);
                                                    });
                                                    cx.notify();
                                                }))
                                                .child("Cancel"),
                                        )
                                    })
                                    .when(!downloading_ai_models && !ai_models.all_installed(), |row| {
                                        let missing_mb = ai_models.missing_approx_mb();
                                        row.child(
                                            div()
                                                .id("ai-mask-models-download-all")
                                                .px_2p5()
                                                .py(px(4.0))
                                                .rounded_sm()
                                                .bg(rgb(ACCENT_BLUE))
                                                .text_size(px(11.0))
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                .text_color(rgb(0xffffff))
                                                .cursor_pointer()
                                                .on_click(cx.listener(|win, _, window, cx| {
                                                    win.app.update(cx, |a, cx| {
                                                        a.download_ai_mask_models(None, window, cx);
                                                    });
                                                    cx.notify();
                                                }))
                                                .child(format!("Download All (~{missing_mb} MB)")),
                                        )
                                    })
                                    .when(!downloading_ai_models && ai_models.any_installed(), |row| {
                                        row.child(
                                            div()
                                                .id("ai-mask-models-remove-all")
                                                .px_2()
                                                .py(px(4.0))
                                                .rounded_sm()
                                                .bg(rgb(BG_CARD))
                                                .hover(|s| s.bg(rgb(0x452227)))
                                                .text_size(px(10.5))
                                                .text_color(rgb(TEXT_SECONDARY))
                                                .cursor_pointer()
                                                .on_click(cx.listener(|win, _, _, cx| {
                                                    win.app.update(cx, |a, cx| {
                                                        a.remove_ai_mask_model_ui(None, cx);
                                                    });
                                                    cx.notify();
                                                }))
                                                .child("Remove All"),
                                        )
                                    }),
                            ),
                    )
                    .when_some(ai_dl_status, |card, msg| {
                        card.child(
                            div()
                                .px_2()
                                .py_1()
                                .rounded_sm()
                                .bg(rgb(BG_INPUT))
                                .text_size(px(11.0))
                                .text_color(rgb(0x93c5fd))
                                .child(msg),
                        )
                    })
                    .children(AI_MASK_MODEL_SPECS.iter().map(|spec| {
                        let kind = spec.kind;
                        let installed = ai_models.is_installed(kind);
                        let id_prefix = match kind {
                            AiMaskModelKind::Subject => "aimask-subject",
                            AiMaskModelKind::Sky => "aimask-sky",
                            AiMaskModelKind::Object => "aimask-object",
                        };
                        div()
                            .pt_2()
                            .border_t_1()
                            .border_color(rgb(BORDER_HAIRLINE))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_3()
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .flex_wrap()
                                            .gap_1p5()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(gpui::FontWeight::MEDIUM)
                                                    .text_color(rgb(TEXT_PRIMARY))
                                                    .child(format!(
                                                        "{} — {}",
                                                        spec.title, spec.model_title
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .px_1p5()
                                                    .py(px(1.0))
                                                    .rounded_sm()
                                                    .bg(rgb(BG_CARD))
                                                    .text_size(px(9.5))
                                                    .text_color(rgb(TEXT_SECONDARY))
                                                    .child(format!(
                                                        "{} · ~{} MB · {}",
                                                        spec.license_name,
                                                        spec.approx_mb(),
                                                        spec.repository
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .px_1p5()
                                                    .py(px(1.0))
                                                    .rounded_sm()
                                                    .bg(if installed {
                                                        rgb(0x163826)
                                                    } else {
                                                        rgb(0x3a2a16)
                                                    })
                                                    .text_size(px(10.0))
                                                    .text_color(if installed {
                                                        rgb(0x86efac)
                                                    } else {
                                                        rgb(0xfcd34d)
                                                    })
                                                    .child(if installed {
                                                        "Installed ✓"
                                                    } else {
                                                        "Not Installed"
                                                    }),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(10.5))
                                            .text_color(rgb(TEXT_MUTED))
                                            .child(spec.detail),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .when(!installed, |row| {
                                        row.child(
                                            div()
                                                .id(ElementId::Name(SharedString::from(format!(
                                                    "{id_prefix}-dl"
                                                ))))
                                                .px_2p5()
                                                .py(px(4.0))
                                                .rounded_sm()
                                                .bg(if downloading_ai_models {
                                                    rgb(BG_CARD)
                                                } else {
                                                    rgb(ACCENT_BLUE)
                                                })
                                                .text_size(px(11.0))
                                                .text_color(rgb(0xffffff))
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |win, _, window, cx| {
                                                    win.app.update(cx, |a, cx| {
                                                        a.download_ai_mask_models(
                                                            Some(kind),
                                                            window,
                                                            cx,
                                                        );
                                                    });
                                                    cx.notify();
                                                }))
                                                .child("Download"),
                                        )
                                    })
                                    .when(installed, |row| {
                                        row.child(
                                            div()
                                                .id(ElementId::Name(SharedString::from(format!(
                                                    "{id_prefix}-rm"
                                                ))))
                                                .px_2()
                                                .py(px(4.0))
                                                .rounded_sm()
                                                .bg(rgb(BG_CARD))
                                                .hover(|s| s.bg(rgb(0x452227)))
                                                .text_size(px(10.5))
                                                .text_color(rgb(TEXT_SECONDARY))
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |win, _, _, cx| {
                                                    win.app.update(cx, |a, cx| {
                                                        a.remove_ai_mask_model_ui(Some(kind), cx);
                                                    });
                                                    cx.notify();
                                                }))
                                                .child("Remove"),
                                        )
                                    }),
                            )
                    }))
                    .child(
                        div()
                            .pt_2()
                            .border_t_1()
                            .border_color(rgb(BORDER_HAIRLINE))
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_1p5()
                            .child(
                                div()
                                    .text_size(px(10.0))
                                    .text_color(rgb(TEXT_MUTED))
                                    .child("Sports Vision ONNX:"),
                            )
                            .child(badge(vision.jersey_ocr_installed, "Jersey/Bib OCR ONNX"))
                            .child(badge(vision.clothing_reid_installed, "OSNet Clothing ReID ONNX")),
                    )
                    .child(
                        div()
                            .text_size(px(10.0))
                            .text_color(rgb(TEXT_MUTED))
                            .child(format!(
                                "Models folder: {} · Built-in Oklab-refined fallbacks stay active automatically when optional ONNX weights are not installed.",
                                models_dir().display()
                            )),
                    ),
            )
    }

    pub(super) fn render_tools_sync_tab(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let c2pa_probe = probe_c2pa_toolchain(&self.c2pa_settings);
        let dng_ok = is_dng_converter_available(&self.dng_settings);
        let sign_default = self.c2pa_settings.sign_on_export;
        let cur_alg = self.c2pa_settings.alg;
        let dng_enabled = self.dng_settings.enabled;
        let sync_enabled = self.sync_settings.enabled;
        let cur_policy = self.sync_settings.conflict_policy;

        let badge = |ok: bool, label: &str| {
            div()
                .px_2()
                .py(px(2.0))
                .rounded_sm()
                .bg(if ok { rgb(0x163222) } else { rgb(0x2a2420) })
                .border_1()
                .border_color(if ok { rgb(ACCENT_GREEN) } else { rgb(0x6b4f2a) })
                .text_size(px(10.0))
                .text_color(if ok { rgb(0x86efac) } else { rgb(0xfdba74) })
                .child(format!("{} {label}", if ok { "✓" } else { "•" }))
        };

        div()
            .flex()
            .flex_col()
            .gap_5()
            // 1. Cryptographic C2PA Signing & PKCS#12 Import
            .child(
                div()
                    .p_4()
                    .rounded_lg()
                    .bg(rgb(BG_GROUP))
                    .border_1()
                    .border_color(rgb(BORDER_HAIRLINE))
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child("Cryptographic C2PA Signing & PKCS#12 Credentials"),
                            )
                            .child(
                                div()
                                    .id("btn-c2pa-save")
                                    .px_2p5()
                                    .py_1()
                                    .rounded_sm()
                                    .bg(rgb(ACCENT_BLUE))
                                    .text_xs()
                                    .text_color(rgb(0xffffff))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|win, _, _, cx| {
                                        win.commit_transcription_and_tools_buffers();
                                        match save_c2pa_settings(&win.c2pa_settings) {
                                            Ok(()) => win.set_banner(true, "Saved C2PA signing settings"),
                                            Err(e) => win.set_banner(false, format!("Save failed: {e}")),
                                        }
                                        cx.notify();
                                    }))
                                    .child("Save C2PA"),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_1p5()
                            .child(badge(c2pa_probe.c2patool_found, "c2patool"))
                            .child(badge(c2pa_probe.openssl_found, "openssl"))
                            .child(badge(c2pa_probe.cert_present, "Signing Cert PEM"))
                            .child(badge(c2pa_probe.key_present, "Private Key PEM")),
                    )
                    .when(!self.c2pa_settings.imported_subject.is_empty(), |col| {
                        col.child(
                            div()
                                .p_2()
                                .rounded_sm()
                                .bg(rgb(0x18261f))
                                .border_1()
                                .border_color(rgb(0x234e36))
                                .text_size(px(10.5))
                                .text_color(rgb(0xa7f3d0))
                                .child(format!(
                                    "Active Cert: {} · Issuer: {} · Expires: {}",
                                    self.c2pa_settings.imported_subject,
                                    self.c2pa_settings.imported_issuer,
                                    self.c2pa_settings.imported_not_after
                                )),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_1p5()
                            .child(
                                div()
                                    .id("btn-c2pa-default-toggle")
                                    .px_2p5()
                                    .py_1()
                                    .rounded_sm()
                                    .bg(if sign_default { rgb(0x1f364d) } else { rgb(BG_CARD) })
                                    .border_1()
                                    .border_color(if sign_default {
                                        rgb(ACCENT_BLUE)
                                    } else {
                                        rgb(BORDER_HAIRLINE)
                                    })
                                    .text_xs()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|win, _, _, cx| {
                                        win.c2pa_settings.sign_on_export =
                                            !win.c2pa_settings.sign_on_export;
                                        let _ = save_c2pa_settings(&win.c2pa_settings);
                                        cx.notify();
                                    }))
                                    .child(if sign_default {
                                        "✓ Sign Exports Automatically"
                                    } else {
                                        "Sign Exports Automatically"
                                    }),
                            )
                            .children(C2paSigningAlg::ALL.into_iter().map(|alg| {
                                let active = cur_alg == alg;
                                div()
                                    .id(ElementId::Name(SharedString::from(format!(
                                        "c2pa-alg-{alg:?}"
                                    ))))
                                    .px_2()
                                    .py_1()
                                    .rounded_sm()
                                    .bg(if active { rgb(ACCENT_BLUE) } else { rgb(BG_CARD) })
                                    .text_size(px(10.5))
                                    .text_color(rgb(0xffffff))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |win, _, _, cx| {
                                        win.c2pa_settings.alg = alg;
                                        let _ = save_c2pa_settings(&win.c2pa_settings);
                                        cx.notify();
                                    }))
                                    .child(alg.label())
                            })),
                    )
                    .child(self.render_text_input(
                        SettingsInputId::C2paToolPath,
                        "c2patool Path",
                        "/opt/homebrew/bin/c2patool",
                        cx,
                    ))
                    .child(self.render_text_input(
                        SettingsInputId::C2paAuthor,
                        "C2PA Author / Organization",
                        "Photographer or Agency Name",
                        cx,
                    ))
                    .child(self.render_text_input(
                        SettingsInputId::C2paTsaUrl,
                        "Timestamp Authority (TSA) URL",
                        "http://timestamp.digicert.com",
                        cx,
                    ))
                    .child(self.render_text_input(
                        SettingsInputId::C2paP12Passphrase,
                        "PKCS#12 (.p12 / .pfx) Passphrase (used only during import)",
                        "Enter passphrase before clicking Import .p12/.pfx",
                        cx,
                    ))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .id("btn-c2pa-import-p12")
                                    .px_3()
                                    .py_1p5()
                                    .rounded_sm()
                                    .bg(rgb(0x253858))
                                    .border_1()
                                    .border_color(rgb(ACCENT_BLUE))
                                    .text_xs()
                                    .text_color(rgb(0xffffff))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|win, _, _, cx| {
                                        let pass = win.c2pa_p12_pass_buf.value.clone();
                                        let openssl_bin = win.c2pa_settings.openssl_path.clone();
                                        let rx = cx.prompt_for_paths(PathPromptOptions {
                                            files: true,
                                            directories: false,
                                            multiple: false,
                                            prompt: Some("Select PKCS#12 (.p12 / .pfx) Credential".into()),
                                        });
                                        cx.spawn(async move |this, cx| {
                                            if let Ok(Ok(Some(paths))) = rx.await
                                                && let Some(p12_path) = paths.into_iter().next()
                                            {
                                                let res = cx
                                                    .background_executor()
                                                    .spawn(async move {
                                                        import_pkcs12_credential(
                                                            &openssl_bin,
                                                            &p12_path,
                                                            &pass,
                                                            &c2pa_credentials_dir(),
                                                        )
                                                    })
                                                    .await;
                                                let _ = this.update(cx, |win, cx| {
                                                    win.c2pa_p12_pass_buf.clear();
                                                    match res {
                                                        Ok(info) => {
                                                            win.c2pa_settings.cert_pem_path = info
                                                                .cert_pem_path
                                                                .to_string_lossy()
                                                                .to_string();
                                                            win.c2pa_settings.private_key_pem_path =
                                                                info.key_pem_path
                                                                    .to_string_lossy()
                                                                    .to_string();
                                                            win.c2pa_settings.ca_chain_pem_path = info
                                                                .ca_chain_pem_path
                                                                .map(|p| p.to_string_lossy().to_string())
                                                                .unwrap_or_default();
                                                            win.c2pa_settings.imported_subject =
                                                                info.subject.clone();
                                                            win.c2pa_settings.imported_issuer =
                                                                info.issuer;
                                                            win.c2pa_settings.imported_not_after =
                                                                info.not_after;
                                                            let _ = save_c2pa_settings(&win.c2pa_settings);
                                                            win.set_banner(
                                                                true,
                                                                format!(
                                                                    "Imported PKCS#12 credential ({})",
                                                                    info.subject
                                                                ),
                                                            );
                                                        }
                                                        Err(e) => {
                                                            win.set_banner(
                                                                false,
                                                                format!("PKCS#12 import failed: {e}"),
                                                            );
                                                        }
                                                    }
                                                    cx.notify();
                                                });
                                            }
                                        })
                                        .detach();
                                    }))
                                    .child("Import .p12 / .pfx Credential…"),
                            )
                            .child(
                                div()
                                    .id("btn-c2pa-validate-chain")
                                    .px_3()
                                    .py_1p5()
                                    .rounded_sm()
                                    .bg(rgb(BG_CARD))
                                    .border_1()
                                    .border_color(rgb(BORDER_HAIRLINE))
                                    .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                    .text_xs()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|win, _, _, cx| {
                                        let cert = PathBuf::from(win.c2pa_settings.cert_pem_path.trim());
                                        let chain = PathBuf::from(win.c2pa_settings.ca_chain_pem_path.trim());
                                        let trust = PathBuf::from(win.c2pa_settings.trust_anchors_pem_path.trim());
                                        match validate_certificate_chain(
                                            &win.c2pa_settings.openssl_path,
                                            &cert,
                                            chain.is_file().then_some(chain.as_path()),
                                            trust.is_file().then_some(trust.as_path()),
                                        ) {
                                            Ok(v) => win.set_banner(
                                                v.valid,
                                                format!("Cert chain: {} ({})", v.detail, v.not_after),
                                            ),
                                            Err(e) => win.set_banner(false, format!("Validation error: {e}")),
                                        }
                                        cx.notify();
                                    }))
                                    .child("Validate Cert Chain"),
                            ),
                    ),
            )
            // 2. Adobe DNG Converter Fallback & Export Codecs
            .child(
                div()
                    .p_4()
                    .rounded_lg()
                    .bg(rgb(BG_GROUP))
                    .border_1()
                    .border_color(rgb(BORDER_HAIRLINE))
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child("Export Codecs (AVIF / JPEG XL) & Adobe DNG Converter Fallback"),
                            )
                            .child(
                                div()
                                    .id("btn-dng-save")
                                    .px_2p5()
                                    .py_1()
                                    .rounded_sm()
                                    .bg(rgb(ACCENT_BLUE))
                                    .text_xs()
                                    .text_color(rgb(0xffffff))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|win, _, _, cx| {
                                        win.commit_transcription_and_tools_buffers();
                                        match save_dng_converter_settings(&win.dng_settings) {
                                            Ok(()) => win.set_banner(true, "Saved Adobe DNG Converter settings"),
                                            Err(e) => win.set_banner(false, format!("Save failed: {e}")),
                                        }
                                        cx.notify();
                                    }))
                                    .child("Save DNG Settings"),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_1p5()
                            .child(badge(true, "Pure-Rust AVIF 8/10-bit PQ/HLG (ravif)"))
                            .child(badge(dng_ok, "Adobe DNG Converter")),
                    )
                    .child(
                        div()
                            .id("btn-dng-enable")
                            .px_2p5()
                            .py_1()
                            .rounded_sm()
                            .bg(if dng_enabled { rgb(0x1f364d) } else { rgb(BG_CARD) })
                            .border_1()
                            .border_color(if dng_enabled {
                                rgb(ACCENT_BLUE)
                            } else {
                                rgb(BORDER_HAIRLINE)
                            })
                            .text_xs()
                            .cursor_pointer()
                            .on_click(cx.listener(|win, _, _, cx| {
                                win.dng_settings.enabled = !win.dng_settings.enabled;
                                let _ = save_dng_converter_settings(&win.dng_settings);
                                cx.notify();
                            }))
                            .child(if dng_enabled {
                                "✓ Auto-convert unsupported RAW files via Adobe DNG Converter"
                            } else {
                                "Enable Adobe DNG Converter Fallback"
                            }),
                    )
                    .child(self.render_text_input(
                        SettingsInputId::DngConverterPath,
                        "Adobe DNG Converter Binary Path",
                        "/Applications/Adobe DNG Converter.app/Contents/MacOS/Adobe DNG Converter",
                        cx,
                    )),
            )
            // 3. Cross-Device Preferences & Template Sync
            .child(
                div()
                    .p_4()
                    .rounded_lg()
                    .bg(rgb(BG_GROUP))
                    .border_1()
                    .border_color(rgb(BORDER_HAIRLINE))
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child("Cross-Device Preferences & Template Sync"),
                            )
                            .child(
                                div()
                                    .id("btn-sync-now")
                                    .px_3()
                                    .py_1()
                                    .rounded_sm()
                                    .bg(rgb(ACCENT_GREEN))
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(rgb(0x052e16))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|win, _, _, cx| {
                                        win.commit_transcription_and_tools_buffers();
                                        match run_device_sync(&mut win.sync_settings) {
                                            Ok(rep) => win.set_banner(true, rep.summary()),
                                            Err(e) => win.set_banner(false, format!("Sync failed: {e}")),
                                        }
                                        cx.notify();
                                    }))
                                    .child("Sync Now"),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_1p5()
                            .child(
                                div()
                                    .id("btn-sync-toggle")
                                    .px_2p5()
                                    .py_1()
                                    .rounded_sm()
                                    .bg(if sync_enabled { rgb(0x1f364d) } else { rgb(BG_CARD) })
                                    .border_1()
                                    .border_color(if sync_enabled {
                                        rgb(ACCENT_BLUE)
                                    } else {
                                        rgb(BORDER_HAIRLINE)
                                    })
                                    .text_xs()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|win, _, _, cx| {
                                        win.sync_settings.enabled = !win.sync_settings.enabled;
                                        let _ = save_device_sync_settings(&win.sync_settings);
                                        cx.notify();
                                    }))
                                    .child(if sync_enabled {
                                        "✓ Device Sync Enabled"
                                    } else {
                                        "Enable Device Sync"
                                    }),
                            )
                            .children(SyncConflictPolicy::ALL.into_iter().map(|pol| {
                                let active = cur_policy == pol;
                                div()
                                    .id(ElementId::Name(SharedString::from(format!(
                                        "sync-pol-{pol:?}"
                                    ))))
                                    .px_2()
                                    .py_1()
                                    .rounded_sm()
                                    .bg(if active { rgb(ACCENT_BLUE) } else { rgb(BG_CARD) })
                                    .text_size(px(10.5))
                                    .text_color(rgb(0xffffff))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |win, _, _, cx| {
                                        win.sync_settings.conflict_policy = pol;
                                        let _ = save_device_sync_settings(&win.sync_settings);
                                        cx.notify();
                                    }))
                                    .child(pol.label())
                            })),
                    )
                    .child(self.render_text_input(
                        SettingsInputId::SyncFolderPath,
                        "Shared Sync Folder (iCloud Drive, Dropbox, Syncthing, Nextcloud)",
                        "~/Library/Mobile Documents/com~apple~CloudDocs/AagedalPhotoAgentSync",
                        cx,
                    ))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .text_color(rgb(TEXT_MUTED))
                                    .child(format!(
                                        "Last synced: {}",
                                        self.sync_settings
                                            .last_sync_utc
                                            .as_deref()
                                            .unwrap_or("Never")
                                    )),
                            )
                            .child(
                                div()
                                    .id("btn-sync-pick-dir")
                                    .px_2p5()
                                    .py_1()
                                    .rounded_sm()
                                    .bg(rgb(BG_CARD))
                                    .border_1()
                                    .border_color(rgb(BORDER_HAIRLINE))
                                    .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                                    .text_xs()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|_win, _, _, cx| {
                                        let rx = cx.prompt_for_paths(PathPromptOptions {
                                            files: false,
                                            directories: true,
                                            multiple: false,
                                            prompt: Some("Choose Sync Folder".into()),
                                        });
                                        cx.spawn(async move |this, cx| {
                                            if let Ok(Ok(Some(paths))) = rx.await
                                                && let Some(dir) = paths.into_iter().next()
                                            {
                                                let _ = this.update(cx, |win, cx| {
                                                    let s = dir.to_string_lossy().to_string();
                                                    win.sync_folder_buf.set_value(&s);
                                                    win.sync_settings.sync_folder = s;
                                                    let _ = save_device_sync_settings(&win.sync_settings);
                                                    win.set_banner(true, "Updated sync folder path");
                                                    cx.notify();
                                                });
                                            }
                                        })
                                        .detach();
                                    }))
                                    .child("Choose Folder…"),
                            ),
                    ),
            )
    }
}
