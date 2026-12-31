//! Settings → Transcription & Tools → Sports Vision: the PaddleOCR jersey models (download,
//! progress, remove) and, on macOS, which engine reads jersey numbers (S20).

use super::*;
use crate::jersey_ocr::{OcrEnginePreference, paddle};

impl SettingsWindow {
    /// Polls a running download so its progress redraws, and reports how it ended.
    fn watch_jersey_ocr_download(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(std::time::Duration::from_millis(200)).await;
                let Some(job) = paddle::current_download() else { break };
                let finished = job.result();
                let alive = this
                    .update(cx, |win, cx| {
                        if let Some(result) = &finished {
                            match result {
                                Ok(()) => win.set_banner(true, "Jersey OCR models installed"),
                                Err(e) => win.set_banner(false, format!("Jersey OCR download failed: {e}")),
                            }
                            paddle::clear_finished_download();
                        }
                        cx.notify();
                    })
                    .is_ok();
                if finished.is_some() || !alive {
                    break;
                }
            }
        })
        .detach();
    }

    pub(super) fn render_jersey_ocr_models(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let installed = paddle::is_installed();
        let job = paddle::current_download().filter(|j| j.result().is_none());
        let size = format!("{:.1} MB", paddle::total_bytes() as f64 / 1_000_000.0);
        let status = match &job {
            Some(job) if job.progress.is_verifying() => "Verifying…".to_string(),
            Some(job) => format!("Downloading… {:.0}%", job.fraction() * 100.0),
            None if installed => "Installed".to_string(),
            None => format!("Not installed ({size})"),
        };
        let button = |id: &'static str, label: &'static str| {
            div()
                .id(id)
                .flex_shrink_0()
                .px_2()
                .py(px(3.0))
                .rounded_sm()
                .bg(rgb(BG_CARD))
                .border_1()
                .border_color(rgb(BORDER_HAIRLINE))
                .hover(|s| s.bg(rgb(BG_CARD_HOVER)))
                .text_size(px(10.5))
                .text_color(rgb(TEXT_SECONDARY))
                .cursor_pointer()
                .child(label)
        };
        let action = match (&job, installed) {
            (Some(_), _) => button("jersey-ocr-cancel", "Cancel")
                .on_click(cx.listener(|_, _, _, cx| {
                    if let Some(job) = paddle::current_download() {
                        job.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                    }
                    cx.notify();
                }))
                .into_any_element(),
            (None, true) => button("jersey-ocr-remove", "Remove")
                .on_click(cx.listener(|win, _, _, cx| {
                    match paddle::remove() {
                        Ok(()) => win.set_banner(true, "Removed the jersey OCR models"),
                        Err(e) => win.set_banner(false, format!("Couldn't remove the jersey OCR models: {e}")),
                    }
                    cx.notify();
                }))
                .into_any_element(),
            (None, false) => button("jersey-ocr-download", "Download")
                .on_click(cx.listener(|win, _, _, cx| {
                    paddle::start_download();
                    win.watch_jersey_ocr_download(cx);
                    cx.notify();
                }))
                .into_any_element(),
        };
        let current = OcrEnginePreference::current();
        let engine_picker = cfg!(target_os = "macos").then(|| {
            div()
                .flex()
                .items_center()
                .gap_1p5()
                .child(div().text_size(px(10.0)).text_color(rgb(TEXT_MUTED)).child("Jersey numbers read by:"))
                .children(OcrEnginePreference::ALL.into_iter().map(|pref| {
                    let on = pref == current;
                    let label = match pref {
                        OcrEnginePreference::Auto => "Automatic (Apple Vision)",
                        other => other.label(),
                    };
                    div()
                        .id(SharedString::from(format!("jersey-ocr-engine-{}", pref.raw_value())))
                        .px_2()
                        .py(px(2.0))
                        .rounded_sm()
                        .text_size(px(10.0))
                        .cursor_pointer()
                        .when(on, |d| d.bg(rgb(ACCENT_BLUE)).text_color(rgb(0xffffff)))
                        .when(!on, |d| d.bg(rgb(BG_CARD)).text_color(rgb(TEXT_SECONDARY)))
                        .on_click(cx.listener(move |_, _, _, cx| {
                            pref.save();
                            cx.notify();
                        }))
                        .child(label)
                }))
        });
        let note = if cfg!(target_os = "macos") {
            "PaddleOCR (PP-OCRv4 detector, PP-OCRv5 English recogniser, Apache-2.0) is optional on macOS; Apple Vision reads jersey numbers unless PaddleOCR is chosen."
        } else {
            "PaddleOCR (PP-OCRv4 detector, PP-OCRv5 English recogniser, Apache-2.0) reads jersey numbers. Scan Jerseys needs it."
        };
        div()
            .pt_2()
            .border_t_1()
            .border_color(rgb(BORDER_HAIRLINE))
            .flex()
            .flex_col()
            .gap_1p5()
            .child(
                div()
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
                                    .text_size(px(11.0))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .child(format!("Jersey OCR models — {status}")),
                            )
                            .child(div().text_size(px(10.0)).text_color(rgb(TEXT_MUTED)).child(note)),
                    )
                    .child(action),
            )
            .children(engine_picker)
    }
}
