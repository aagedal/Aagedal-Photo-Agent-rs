//! Opt-in timing log for performance checks.
//!
//! Set `APA_PERF_LOG=1` to print `[perf] <unix ms> <event> <detail>` lines to stderr: startup
//! milestones, folder loading, frame times (render to the end of paint, summarised once per
//! second while frames are drawn) and process exit. `APA_PERF_T0=<unix ms>` (the time the
//! launcher spawned the process) adds a `since_spawn_ms` to the first-paint line.
//! `APA_PERF_SCRIPT=1` also runs the scripted scenario in `app::perf_probe`, and
//! `APA_PERF_START_DELAY_MS` pauses `main` so a profiler (`sample <pid>`) can attach first.
//!
//! Everything here is a no-op unless the variable is set, and the checks are a cached bool.

use std::fmt::Display;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

fn env_flag(name: &str) -> bool {
    std::env::var_os(name).is_some_and(|v| !v.is_empty() && v != "0")
}

/// True when `APA_PERF_LOG` (or `APA_PERF_SCRIPT`) is set.
pub fn enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| env_flag("APA_PERF_LOG") || env_flag("APA_PERF_SCRIPT"))
}

/// True when the scripted scenario should run (`APA_PERF_SCRIPT`).
pub fn script_enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| env_flag("APA_PERF_SCRIPT"))
}

pub fn unix_ms() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64() * 1000.0)
        .unwrap_or(0.0)
}

pub fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

/// Logs one event line.
pub fn mark(event: &str, detail: impl Display) {
    if enabled() {
        eprintln!("[perf] {:.1} {event} {detail}", unix_ms());
    }
}

/// User plus system CPU time this process has used, in milliseconds.
pub fn cpu_time_ms() -> f64 {
    // SAFETY: getrusage only writes the struct we pass.
    unsafe {
        let mut usage: libc::rusage = std::mem::zeroed();
        if libc::getrusage(libc::RUSAGE_SELF, &mut usage) != 0 {
            return 0.0;
        }
        let tv = |t: libc::timeval| t.tv_sec as f64 * 1000.0 + t.tv_usec as f64 / 1000.0;
        tv(usage.ru_utime) + tv(usage.ru_stime)
    }
}

extern "C" fn log_process_exit() {
    eprintln!("[perf] {:.1} process_exit cpu_ms={:.0}", unix_ms(), cpu_time_ms());
}

/// Call first thing in `main`.
pub fn init() {
    if !enabled() {
        return;
    }
    // SAFETY: registering a plain extern "C" fn.
    unsafe {
        libc::atexit(log_process_exit);
    }
    mark("main_start", format_args!("cpu_ms={:.0}", cpu_time_ms()));
    // Time for a profiler (`sample <pid>`) to attach before startup work begins.
    if let Some(delay) = std::env::var("APA_PERF_START_DELAY_MS").ok().and_then(|v| v.parse().ok()) {
        std::thread::sleep(Duration::from_millis(delay));
    }
}

/// Preference reads so far (`SwiftDefaults::get`), reported with the frame summary.
pub fn defaults_reads() -> u64 {
    crate::swift_defaults::READ_COUNT.load(Ordering::Relaxed)
}

/// Wall time of `f`, added (in nanoseconds) to `total` when logging is on.
#[inline]
pub fn timed<R>(total: &AtomicU64, f: impl FnOnce() -> R) -> R {
    if !enabled() {
        return f();
    }
    let start = Instant::now();
    let out = f();
    total.fetch_add(start.elapsed().as_nanos() as u64, Ordering::Relaxed);
    out
}

// MARK: Frames

struct FrameState {
    begin: Option<Instant>,
    window_start: Instant,
    frames: u32,
    total: Duration,
    max: Duration,
    painted: u64,
    last_paint: Option<Instant>,
    first_paint_logged: bool,
    /// Events waiting for the next completed paint: (name, started).
    pending: Vec<(String, Instant)>,
    reads_at_window_start: u64,
}

fn frames() -> &'static Mutex<FrameState> {
    static STATE: OnceLock<Mutex<FrameState>> = OnceLock::new();
    STATE.get_or_init(|| {
        Mutex::new(FrameState {
            begin: None,
            window_start: Instant::now(),
            frames: 0,
            total: Duration::ZERO,
            max: Duration::ZERO,
            painted: 0,
            last_paint: None,
            first_paint_logged: false,
            pending: Vec::new(),
            reads_at_window_start: 0,
        })
    })
}

/// Call at the start of the main window's `render`.
pub fn frame_begin() {
    if !enabled() {
        return;
    }
    let mut st = frames().lock().unwrap_or_else(|e| e.into_inner());
    st.begin = Some(Instant::now());
}

/// Call from the last element painted in the main window.
pub fn frame_painted() {
    if !enabled() {
        return;
    }
    let now = Instant::now();
    let mut st = frames().lock().unwrap_or_else(|e| e.into_inner());
    let took = st.begin.take().map(|b| now - b).unwrap_or_default();
    st.frames += 1;
    st.painted += 1;
    st.last_paint = Some(now);
    st.total += took;
    st.max = st.max.max(took);
    if !st.first_paint_logged {
        st.first_paint_logged = true;
        let since_spawn = std::env::var("APA_PERF_T0")
            .ok()
            .and_then(|v| v.parse::<f64>().ok())
            .map(|t0| format!(" since_spawn_ms={:.0}", unix_ms() - t0))
            .unwrap_or_default();
        mark("first_paint", format_args!("frame_ms={:.1}{since_spawn}", ms(took)));
    }
    for (name, started) in std::mem::take(&mut st.pending) {
        mark(&name, format_args!("ms={:.1}", ms(now - started)));
    }
    let window = now - st.window_start;
    if window >= Duration::from_secs(1) {
        let reads = defaults_reads();
        mark(
            "frames",
            format_args!(
                "n={} avg_ms={:.2} max_ms={:.2} window_s={:.2} defaults_reads={}",
                st.frames,
                ms(st.total) / st.frames.max(1) as f64,
                ms(st.max),
                window.as_secs_f64(),
                reads - st.reads_at_window_start,
            ),
        );
        st.window_start = now;
        st.frames = 0;
        st.total = Duration::ZERO;
        st.max = Duration::ZERO;
        st.reads_at_window_start = reads;
    }
}

/// Logs `name` with the time from `started` to the end of the next completed paint.
pub fn await_paint_since(name: impl Into<String>, started: Instant) {
    if !enabled() {
        return;
    }
    let mut st = frames().lock().unwrap_or_else(|e| e.into_inner());
    st.pending.push((name.into(), started));
}

// MARK: Folder loads

/// Per-photo work in the folder loader (nanoseconds, summed over worker threads).
pub static FOLDER_META_NS: AtomicU64 = AtomicU64::new(0);
pub static FOLDER_THUMB_NS: AtomicU64 = AtomicU64::new(0);

struct FolderLoad {
    generation: u64,
    started: Instant,
    first_batch_logged: bool,
    done_logged: bool,
}

fn folder_load() -> &'static Mutex<Option<FolderLoad>> {
    static STATE: OnceLock<Mutex<Option<FolderLoad>>> = OnceLock::new();
    STATE.get_or_init(|| Mutex::new(None))
}

/// The browser started loading a folder (`generation` is its thumbnail load generation).
pub fn folder_load_begin(generation: u64, dir: &std::path::Path) {
    if !enabled() {
        return;
    }
    FOLDER_META_NS.store(0, Ordering::Relaxed);
    FOLDER_THUMB_NS.store(0, Ordering::Relaxed);
    *folder_load().lock().unwrap_or_else(|e| e.into_inner()) =
        Some(FolderLoad { generation, started: Instant::now(), first_batch_logged: false, done_logged: false });
    mark("folder_load_begin", format_args!("gen={generation} dir={}", dir.display()));
}

/// Loader progress: `loaded` of `total` photos have metadata and a thumbnail attempt. Logs
/// when the first screenful (24) is in and painted, and when the whole folder is.
pub fn folder_load_progress(generation: u64, loaded: usize, total: usize) {
    if !enabled() {
        return;
    }
    let mut guard = folder_load().lock().unwrap_or_else(|e| e.into_inner());
    let Some(load) = guard.as_mut().filter(|l| l.generation == generation) else {
        return;
    };
    let elapsed = ms(load.started.elapsed());
    if !load.first_batch_logged && loaded >= total.min(24) {
        load.first_batch_logged = true;
        mark("folder_first_screen_loaded", format_args!("ms={elapsed:.1} loaded={loaded}"));
        await_paint_since("folder_first_screen_painted", load.started);
    }
    if !load.done_logged && loaded >= total {
        load.done_logged = true;
        mark(
            "folder_indexed",
            format_args!(
                "ms={elapsed:.1} photos={total} meta_cpu_ms={:.0} thumb_cpu_ms={:.0}",
                FOLDER_META_NS.load(Ordering::Relaxed) as f64 / 1e6,
                FOLDER_THUMB_NS.load(Ordering::Relaxed) as f64 / 1e6,
            ),
        );
        await_paint_since("folder_indexed_painted", load.started);
    }
}

/// Completed paints so far, and when the last one finished.
pub fn paint_state() -> (u64, Option<Instant>) {
    let st = frames().lock().unwrap_or_else(|e| e.into_inner());
    (st.painted, st.last_paint)
}

/// A GPUI element that reports the end of the frame's paint. Add it as the last child of the
/// window's root when [`enabled`].
pub fn paint_probe() -> impl gpui::IntoElement {
    use gpui::Styled;
    gpui::canvas(|_, _, _| {}, |_, _, _, _| frame_painted())
        .absolute()
        .top_0()
        .left_0()
        .size_0()
}

#[cfg(test)]
mod tests {
    /// Single-threaded folder metadata cost: `APA_PERF_BENCH_DIR=<copied folder> cargo test
    /// --release perf_log::tests::folder_metadata_bench -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn folder_metadata_bench() {
        let Some(dir) = std::env::var_os("APA_PERF_BENCH_DIR").map(std::path::PathBuf::from) else {
            return;
        };
        let started = std::time::Instant::now();
        let photos = crate::decoder::scan_directory(&dir).expect("scan");
        let scan = started.elapsed();
        let started = std::time::Instant::now();
        let mut slowest = (std::time::Duration::ZERO, std::path::PathBuf::new());
        for p in &photos {
            let t = std::time::Instant::now();
            let _ = crate::metadata::read_metadata(&p.path);
            let _ = crate::metadata::sidecar_xmp_revision(&p.path);
            let took = t.elapsed();
            if took > slowest.0 {
                slowest = (took, p.path.clone());
            }
        }
        let read = started.elapsed();
        eprintln!(
            "[bench] photos={} scan_ms={:.1} metadata_ms={:.1} per_photo_us={:.0} slowest_ms={:.1} ({})",
            photos.len(),
            super::ms(scan),
            super::ms(read),
            read.as_secs_f64() * 1e6 / photos.len().max(1) as f64,
            super::ms(slowest.0),
            slowest.1.display()
        );
    }
}

