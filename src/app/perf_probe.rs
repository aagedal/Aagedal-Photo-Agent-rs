//! Scripted performance scenario (`APA_PERF_SCRIPT=1`, see [`crate::perf_log`]).
//!
//! Drives the app the way a user would once the startup folder is indexed: arrow through
//! photos, open Develop, drag the Exposure slider, return to the browser, switch between two
//! folder tabs (`APA_PERF_SECOND_FOLDER`), idle, and quit. Each step logs a `probe_*` line.
//! Run it against a temp `AAGEDAL_PHOTO_AGENT_DATA_DIR` and a copied photo folder: Develop
//! writes an XMP sidecar.
//!
//! GPUI stops drawing a window macOS reports as occluded (a locked or sleeping display, or a
//! window behind others), so the probe draws frames itself: right after each measured action,
//! and, like a 60 Hz display, whenever the app notified since the last frame. `to_frame` is the
//! time from the action to the end of that frame's paint.

use super::*;
use crate::perf_log::{self, mark, ms};
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::time::Duration;

static DIRTY: AtomicBool = AtomicBool::new(true);
static NOTIFIES: AtomicU64 = AtomicU64::new(0);

struct Stats {
    samples: Vec<f64>,
}

impl Stats {
    fn new() -> Self {
        Self { samples: Vec::new() }
    }
    fn push(&mut self, v: f64) {
        self.samples.push(v);
    }
    fn summary(&self) -> String {
        if self.samples.is_empty() {
            return "n=0".to_string();
        }
        let mut sorted = self.samples.clone();
        sorted.sort_by(|a, b| a.total_cmp(b));
        let n = sorted.len();
        let avg = sorted.iter().sum::<f64>() / n as f64;
        let p50 = sorted[n / 2];
        let p95 = sorted[((n as f64 * 0.95) as usize).min(n - 1)];
        format!("n={n} avg={avg:.1} p50={p50:.1} p95={p95:.1} max={:.1}", sorted[n - 1])
    }
}

/// Renders, lays out and paints the window now (without presenting it).
fn draw_frame(cx: &mut gpui::AsyncWindowContext) -> Instant {
    DIRTY.store(false, Ordering::Relaxed);
    let _ = cx.update(|window, app| {
        window.refresh();
        window.draw(app).clear(app);
    });
    Instant::now()
}

pub(super) fn start(app: &mut PhotoApp, window: &mut Window, cx: &mut Context<PhotoApp>) {
    if !perf_log::script_enabled() {
        return;
    }
    // No face model download into the temp data dir (and no "busy" prompt at quit).
    app.face_model_download.user_removed = true;
    cx.observe_self(|_, _| {
        NOTIFIES.fetch_add(1, Ordering::Relaxed);
        DIRTY.store(true, Ordering::Relaxed);
    })
    .detach();

    // Frame pump: a 60 Hz display's worth of frames while GPUI isn't drawing on its own.
    cx.spawn_in(window, async move |_, cx| {
        loop {
            cx.background_executor().timer(Duration::from_millis(16)).await;
            let gpui_drawing = perf_log::paint_state()
                .1
                .is_some_and(|t| t.elapsed() < Duration::from_millis(50));
            if DIRTY.load(Ordering::Relaxed) && !gpui_drawing {
                draw_frame(cx);
            }
        }
    })
    .detach();

    cx.spawn_in(window, async move |this, cx| {
        macro_rules! sleep {
            ($d:expr) => {
                cx.background_executor().timer($d).await
            };
        }
        macro_rules! wait_until {
            ($timeout:expr, $cond:expr) => {{
                let deadline = Instant::now() + $timeout;
                loop {
                    let done = this.update(cx, $cond).unwrap_or(true);
                    if done || Instant::now() > deadline {
                        break done;
                    }
                    sleep!(Duration::from_millis(5));
                }
            }};
        }
        let indexed = |app: &mut PhotoApp, _: &mut Context<PhotoApp>| {
            !app.photos.is_empty() && app.thumb_loaded_count >= app.photos.len()
        };

        // 1. The startup folder.
        let started = Instant::now();
        let ok = wait_until!(Duration::from_secs(600), indexed);
        let first_dir = this.update(cx, |app, _| app.current_dir.clone()).ok().flatten();
        mark("probe_folder_indexed", format_args!("ok={ok} waited_ms={:.0}", ms(started.elapsed())));
        sleep!(Duration::from_millis(2000));

        // APA_PERF_SCRIPT=startup: only open, index, idle and quit (for checking that a
        // launch with nothing to do writes nothing).
        let startup_only = std::env::var("APA_PERF_SCRIPT").is_ok_and(|v| v == "startup");
        if !startup_only {
            // 2. Selection changes (Right arrow).
            let mut sync = Stats::new();
            let mut frame = Stats::new();
            for _ in 0..40 {
                let t0 = Instant::now();
                let _ = this.update_in(cx, |app, window, cx| app.select_relative(1, false, window, cx));
                sync.push(ms(t0.elapsed()));
                let end = draw_frame(cx);
                frame.push(ms(end - t0));
                sleep!(Duration::from_millis(60));
            }
            mark("probe_selection", format_args!("sync[{}] to_frame[{}]", sync.summary(), frame.summary()));

            // Steady-state frame cost in the browser (nothing changed).
            let mut frame = Stats::new();
            for _ in 0..20 {
                let t0 = Instant::now();
                let end = draw_frame(cx);
                frame.push(ms(end - t0));
                sleep!(Duration::from_millis(20));
            }
            mark("probe_browser_frame", format_args!("frame[{}]", frame.summary()));
            sleep!(Duration::from_millis(500));

            // 3. Develop open.
            let t0 = Instant::now();
            let _ = this.update_in(cx, |app, window, cx| {
                let idx = app.primary_index.unwrap_or(0);
                app.open_in_editor(idx, window, cx);
            });
            let sync_ms = ms(t0.elapsed());
            let ok = wait_until!(Duration::from_secs(60), |app: &mut PhotoApp, _: &mut Context<PhotoApp>| {
                app.working.is_some() && app.rendered_preview.is_some()
            });
            let end = draw_frame(cx);
            mark("probe_develop_open", format_args!("ok={ok} sync_ms={sync_ms:.1} to_frame_ms={:.1}", ms(end - t0)));
            sleep!(Duration::from_millis(1000));

            // 4. Exposure slider drag, one step per frame.
            let _ = this.update(cx, |app, _| {
                app.drag_start_edits = Some(app.current_edits());
                app.active_drag = Some(ActiveSliderDrag { param: SliderParam::Exposure, bounds: Bounds::default() });
            });
            let mut sync = Stats::new();
            let mut frame = Stats::new();
            let mut reprocess = Stats::new();
            for i in 0..90 {
                let v = ((i as f32) / 90.0 * std::f32::consts::TAU).sin() * 1.5;
                let t0 = Instant::now();
                let edit_ms = this
                    .update_in(cx, |app, window, cx| {
                        app.set_slider_value(SliderParam::Exposure, v, false, window, cx);
                        app.last_edit_ms as f64
                    })
                    .unwrap_or(0.0);
                sync.push(ms(t0.elapsed()));
                reprocess.push(edit_ms);
                let end = draw_frame(cx);
                frame.push(ms(end - t0));
            }
            let t0 = Instant::now();
            let _ = this.update_in(cx, |app, window, cx| {
                app.active_drag = None;
                app.finish_edit_drag(window, cx);
            });
            mark(
                "probe_slider",
                format_args!(
                    "sync[{}] reprocess[{}] to_frame[{}] release_ms={:.1}",
                    sync.summary(),
                    reprocess.summary(),
                    frame.summary(),
                    ms(t0.elapsed())
                ),
            );
            sleep!(Duration::from_millis(500));

            // 5. Back to the browser.
            let t0 = Instant::now();
            let _ = this.update_in(cx, |app, window, cx| {
                app.exit_loupe_fullscreen_if_needed(window);
                app.return_to_organize_workspace(cx);
            });
            let end = draw_frame(cx);
            mark("probe_back_to_browser", format_args!("to_frame_ms={:.1}", ms(end - t0)));
            sleep!(Duration::from_millis(1000));

            // 6. Two folder tabs.
            if let (Some(second), Some(first)) =
                (std::env::var_os("APA_PERF_SECOND_FOLDER").map(PathBuf::from), first_dir)
            {
                let t0 = Instant::now();
                let _ = this.update_in(cx, |app, window, cx| {
                    app.open_folder_in_new_tab_or_focus(second.clone(), window, cx)
                });
                let ok = wait_until!(Duration::from_secs(600), indexed);
                mark("probe_second_folder", format_args!("ok={ok} indexed_ms={:.0}", ms(t0.elapsed())));
                sleep!(Duration::from_millis(1000));
                let mut sync = Stats::new();
                let mut frame = Stats::new();
                let mut ready = Stats::new();
                let mut thumbs_at_frame = Stats::new();
                let mut meta_at_frame = Stats::new();
                for round in 0..4 {
                    let target = if round % 2 == 0 { first.clone() } else { second.clone() };
                    let t0 = Instant::now();
                    let _ = this.update_in(cx, |app, window, cx| {
                        app.open_folder_in_new_tab_or_focus(target, window, cx)
                    });
                    sync.push(ms(t0.elapsed()));
                    let end = draw_frame(cx);
                    frame.push(ms(end - t0));
                    // How complete the folder was in that first frame.
                    let (thumbs, meta) = this
                        .update(cx, |app, _| {
                            let n = app.photos.len().max(1) as f64;
                            let t = app.photos.iter().filter(|p| app.thumbnails.contains_key(&p.path)).count();
                            let m = app.photos.iter().filter(|p| app.metadata_map.contains_key(&p.path)).count();
                            (t as f64 / n * 100.0, m as f64 / n * 100.0)
                        })
                        .unwrap_or_default();
                    thumbs_at_frame.push(thumbs);
                    meta_at_frame.push(meta);
                    wait_until!(Duration::from_secs(600), indexed);
                    ready.push(ms(t0.elapsed()));
                    sleep!(Duration::from_millis(500));
                }
                mark(
                    "probe_tab_switch",
                    format_args!(
                        "sync[{}] to_frame[{}] indexed[{}] thumbs_pct_at_frame[{}] meta_pct_at_frame[{}]",
                        sync.summary(),
                        frame.summary(),
                        ready.summary(),
                        thumbs_at_frame.summary(),
                        meta_at_frame.summary()
                    ),
                );
            }
        }

        // 7. Idle.
        sleep!(Duration::from_millis(3000));
        let idle = Duration::from_secs(
            std::env::var("APA_PERF_IDLE_SECS").ok().and_then(|v| v.parse().ok()).unwrap_or(20),
        );
        let cpu0 = perf_log::cpu_time_ms();
        let (paints0, _) = perf_log::paint_state();
        let reads0 = perf_log::defaults_reads();
        let notifies0 = NOTIFIES.load(Ordering::Relaxed);
        let t0 = Instant::now();
        sleep!(idle);
        let wall = ms(t0.elapsed());
        let cpu = perf_log::cpu_time_ms() - cpu0;
        let (paints1, _) = perf_log::paint_state();
        mark(
            "probe_idle",
            format_args!(
                "wall_ms={wall:.0} cpu_ms={cpu:.0} cpu_pct={:.2} frames={} notifies={} defaults_reads={}",
                cpu / wall * 100.0,
                paints1 - paints0,
                NOTIFIES.load(Ordering::Relaxed) - notifies0,
                perf_log::defaults_reads() - reads0,
            ),
        );

        // 8. Quit.
        mark("probe_quit_begin", format_args!("cpu_ms={:.0}", perf_log::cpu_time_ms()));
        for attempt in 0..3 {
            let _ = this.update_in(cx, |_, window, cx| {
                window.dispatch_action(Box::new(crate::menu_actions::Quit), cx);
            });
            sleep!(Duration::from_secs(5));
            let status = this.update(cx, |app, _| app.status_message.clone()).unwrap_or_default();
            mark("probe_quit_retry", format_args!("attempt={attempt} status={status:?}"));
        }
    })
    .detach();
}
