//! Everything beyond the dashboard: the in-game overlays, controller overlay, benchmark runs,
//! gameplay recording and the settings page.
//!
//! Cost when nothing is switched on: one idle hotkey thread and one sleeping controller thread.
//! The stats overlay repaints 4 times a second, the controller overlay only on input, and
//! recording runs on the GPU's video encoder.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui::{self, vec2, Color32, RichText, Vec2};

use super::{App, Surface, C_FPS, DIM, GOOD};
use crate::bench::{self, Summary};
use crate::export;
use crate::telemetry;
use crate::controller::{self, Pad};
use crate::hotkeys::{Action, Hotkeys};
use crate::overlay::{self, Stats};
use crate::recorder::{self, Recorder};
use crate::settings::*;
use crate::win;

fn stats_id() -> egui::ViewportId {
    egui::ViewportId::from_hash_of("gsm-stats-overlay")
}
fn pad_id() -> egui::ViewportId {
    egui::ViewportId::from_hash_of("gsm-controller-overlay")
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Overlay,
    Look,
    Controller,
    Recording,
    Benchmark,
    Hotkeys,
    General,
}

const TABS: [(Tab, &str); 7] = [
    (Tab::Overlay, "Overlay"),
    (Tab::Look, "Look"),
    (Tab::Controller, "Controller"),
    (Tab::Recording, "Recording"),
    (Tab::Benchmark, "Benchmark"),
    (Tab::Hotkeys, "Hotkeys"),
    (Tab::General, "General"),
];

/// Last state applied to an overlay window, so Win32 calls happen only on change.
#[derive(Default)]
struct OvWin {
    hwnd: isize,
    clipped: Option<(i32, i32)>,
    at: Option<Option<(i32, i32)>>,
    capture: Option<bool>,
}

impl OvWin {
    fn find(&mut self, title: &str) -> Option<win::Rect> {
        if self.hwnd != 0 {
            if let Some(r) = win::window_rect(self.hwnd as _) {
                return Some(r);
            }
            *self = OvWin::default();
        }
        self.hwnd = win::find_window(title) as isize;
        (self.hwnd != 0).then(|| win::window_rect(self.hwnd as _)).flatten()
    }
    fn apply(&mut self, at: Option<(i32, i32)>, capture: bool, size: (i32, i32)) {
        if self.hwnd == 0 {
            return;
        }
        win::fix_overlay_style(self.hwnd as _);
        if self.clipped != Some(size) {
            win::clip_to_client(self.hwnd as _);
            self.clipped = Some(size);
        }
        if self.capture != Some(capture) {
            win::set_capture_visible(self.hwnd as _, capture);
            self.capture = Some(capture);
        }
        if self.at != Some(at) {
            win::show_overlay(self.hwnd as _, at);
            self.at = Some(at);
        }
    }
}

pub struct Studio {
    pub s: Settings,
    shared: Arc<Mutex<overlay::Shared>>,
    pad: Arc<Mutex<Pad>>,
    pad_active: Arc<AtomicBool>,
    /// The live overlay was switched on beside an automatic dashboard; not saved.
    auto_live: bool,
    hk: Hotkeys,
    pub open: bool,
    tab: Tab,
    bench: Option<bench::Running>,
    result: Option<Summary>,
    show_result: bool,
    history: Vec<Summary>,
    history_for: String,
    rec: Option<Recorder>,
    logger: Option<telemetry::Logger>,
    /// The running recording gets overlays added afterwards (its file is in Raw).
    rec_raw: Option<std::path::PathBuf>,
    logging_pad: bool,
    rec_dialog: bool,
    recordings: (Instant, Vec<(std::path::PathBuf, String)>),
    preview_size: Vec2,
    toast: Option<(String, Instant)>,
    error: Option<String>,
    stats_win: OvWin,
    pad_win: OvWin,
    windows_alive: bool,
    last_feed: Instant,
    /// This process owns the hotkeys (the separate settings window does not).
    hotkeys: bool,
    /// The settings file as last read or written here, and when that was last checked.
    file: (Instant, Option<std::time::SystemTime>),
}

fn hotkey_list(s: &Settings) -> [String; 4] {
    [s.hk_overlay.clone(), s.hk_pad.clone(), s.hk_bench.clone(), s.hk_record.clone()]
}

impl Studio {
    pub fn new(ctx: &egui::Context, hotkeys: bool) -> Self {
        let file = (Instant::now(), Settings::modified());
        let s = Settings::load();
        let pad_active = Arc::new(AtomicBool::new(false));
        Studio {
            shared: Arc::new(Mutex::new(overlay::Shared {
                settings: s.clone(),
                stats: Stats::default(),
                pad_preview: false,
            })),
            pad: controller::spawn(ctx.clone(), pad_id(), pad_active.clone()),
            pad_active,
            hk: Hotkeys::spawn(ctx.clone(), if hotkeys { hotkey_list(&s) } else { Default::default() }),
            s,
            open: false,
            tab: Tab::Overlay,
            bench: None,
            result: None,
            show_result: false,
            history: Vec::new(),
            history_for: String::new(),
            rec: None,
            logger: None,
            rec_raw: None,
            logging_pad: false,
            rec_dialog: false,
            recordings: (Instant::now() - Duration::from_secs(60), Vec::new()),
            preview_size: vec2(100.0, 10.0),
            auto_live: false,
            toast: None,
            error: None,
            stats_win: OvWin::default(),
            pad_win: OvWin::default(),
            windows_alive: false,
            last_feed: Instant::now() - Duration::from_secs(1),
            hotkeys,
            file,
        }
    }

    fn save(&mut self) {
        self.s.save();
        self.file.1 = Settings::modified();
        if self.hotkeys {
            self.hk.set(hotkey_list(&self.s));
        }
    }

    /// Pick up changes made by the setup or settings window, or by hand.
    fn reload_if_changed(&mut self) {
        if self.file.0.elapsed() < Duration::from_secs(1) {
            return;
        }
        self.file.0 = Instant::now();
        let m = Settings::modified();
        if m.is_some() && m != self.file.1 {
            self.file.1 = m;
            self.s = Settings::load();
            if self.hotkeys {
                self.hk.set(hotkey_list(&self.s));
            }
        }
    }

    /// Open the settings page, on the tab whose name starts with `name` if one does.
    pub fn open_tab(&mut self, name: &str) {
        self.open = true;
        let n = name.to_lowercase();
        if let Some((t, _)) = TABS.iter().find(|(_, label)| !n.is_empty() && label.to_lowercase().starts_with(&n)) {
            self.tab = *t;
        }
    }

    fn toast(&mut self, s: impl Into<String>) {
        self.toast = Some((s.into(), Instant::now()));
    }

    pub fn recording(&self) -> Option<f32> {
        self.rec.as_ref().map(|r| r.start.elapsed().as_secs_f32())
    }
    pub fn benchmarking(&self) -> Option<f32> {
        self.bench.as_ref().map(|b| b.start.elapsed().as_secs_f32())
    }
    /// Repaint the dashboard often while a dialog is open, so sliders feel live.
    pub fn busy(&self) -> bool {
        self.open || self.rec_dialog || self.show_result
    }
}

impl App {
    /// Before the game check: finish a benchmark or recording whose game just closed, while
    /// its frames are still here.
    pub(super) fn studio_before_game_check(&mut self) {
        let gone = self.game.as_ref().is_some_and(|g| !win::process_alive(g.info.pid));
        if gone {
            if self.studio.bench.is_some() {
                self.bench_finish();
            }
            if self.studio.rec.is_some() {
                self.rec_stop();
            }
        }
    }

    /// Runs every dashboard frame.
    pub(super) fn studio_tick(&mut self, ctx: &egui::Context) {
        self.studio.reload_if_changed();
        for a in self.studio.hk.take() {
            match a {
                // Beside an automatic dashboard the live overlay is off; the shortcut adds it for now.
                Action::ToggleOverlay if self.auto_dashboard() => self.studio.auto_live = !self.studio.auto_live,
                Action::ToggleOverlay => {
                    self.studio.s.ov_enabled = !self.studio.s.ov_enabled;
                    self.studio.save();
                }
                Action::ToggleController => {
                    self.studio.s.pad_enabled = !self.studio.s.pad_enabled;
                    self.studio.save();
                }
                Action::Benchmark => self.bench_toggle(),
                Action::Record => {
                    if self.studio.rec.is_some() {
                        self.rec_stop();
                    } else if self.studio.s.rec_ask && self.surface == Surface::Dashboard {
                        self.studio.rec_dialog = true;
                        self.studio.toast("Pick the video overlays on the dashboard");
                    } else {
                        self.rec_start();
                    }
                }
            }
        }
        if self.studio.bench.as_ref().is_some_and(|b| b.done()) {
            self.bench_finish();
        }
        if let Some(r) = &mut self.studio.rec {
            if !r.running() {
                let e = r.last_error();
                self.studio.rec = None;
                self.studio.error = Some(format!("Recording stopped: {}", if e.is_empty() { "FFmpeg exited" } else { &e }));
                self.studio.toast("Recording stopped unexpectedly");
            }
        }
        if self.studio.toast.as_ref().is_some_and(|t| t.1.elapsed() > Duration::from_secs(6)) {
            self.studio.toast = None;
        }

        if self.surface == Surface::Overlay {
            // No window to show these in; the overlay's one-line message has the result.
            self.studio.show_result = false;
            self.studio.rec_dialog = false;
        }
        if self.studio.open {
            self.settings_window(ctx);
        }
        if self.studio.rec_dialog {
            self.rec_dialog(ctx);
        }
        if self.studio.show_result {
            self.result_window(ctx);
        }
        self.overlays(ctx);
    }

    fn feed(&self) -> Stats {
        let g = self.gpu.lock().unwrap().clone();
        let (fps, low1, low01, ft) = match self.fps_stats() {
            Some((a, b, c, d)) => (Some(a), Some(b), Some(c), Some(d)),
            None => (self.rtss_fps, None, None, self.rtss_ft),
        };
        let fg = self.fg().filter(|f| f.multiplier >= 1.3).map(|f| {
            let feats = self.game.as_ref().map(|g| g.features.lock().unwrap().clone()).unwrap_or_default();
            (super::fg_mode_name(&feats, &f), f.base)
        });
        let mut graph = Vec::new();
        if self.studio.s.has(OvItem::Graph) {
            if let Some(game) = &self.game {
                let st = game.pm.state.lock().unwrap();
                let now = Instant::now();
                let v: Vec<f32> = st.frames.iter().filter(|f| now - f.at < Duration::from_secs(4)).map(|f| f.frametime).collect();
                // About one point per 1.5 pt of graph width: average each bucket, keep spikes visible.
                let points = ((self.studio.s.ov_graph_w / 1.5) as usize).clamp(20, 200);
                if !v.is_empty() {
                    let per = v.len().div_ceil(points);
                    graph = v.chunks(per).map(|c| c.iter().copied().fold(0.0, f32::max).max(c.iter().sum::<f32>() / c.len() as f32)).collect();
                }
            }
        }
        Stats {
            fps,
            low1,
            low01,
            frametime: ft,
            graph,
            fg,
            gpu_ok: g.ok,
            gpu_name: if g.in_use { super::short_gpu(&g.name) } else { String::new() },
            gpu_load: g.util,
            gpu_temp: g.temp,
            gpu_power: g.power_w,
            gpu_clock: g.clock_mhz,
            vram: g.vram_used_gb,
            vram_total: g.vram_total_gb,
            cpu_load: self.sys.global_cpu_usage(),
            cpu_temp: self.cpu_temp().map(|t| t.0),
            ram: self.ram_used,
            ram_total: self.ram_total,
            latency: self.latency(),
            clock: super::local_time(),
            rec: self.studio.recording(),
            toast: self.studio.toast.as_ref().map(|t| t.0.clone()),
            preview: false,
        }
    }

    /// The automatic view, currently showing the dashboard: the game screen stays clean.
    fn auto_dashboard(&self) -> bool {
        self.surface == Surface::Dashboard && self.studio.s.view == View::Auto
    }

    fn overlays(&mut self, ctx: &egui::Context) {
        let live = if self.auto_dashboard() { self.studio.auto_live } else { self.studio.s.ov_enabled };
        let s = &self.studio.s;
        let game_hwnd = self.game.as_ref().and_then(|g| g.hwnd);
        let blocked = s.block_with_anticheat && self.game.as_ref().is_some_and(|g| g.features.lock().unwrap().anticheat.is_some());
        let in_front = self.game.as_ref().is_some_and(|g| win::foreground_pid() == Some(g.info.pid));
        let recording = self.studio.rec.is_some();
        // The live overlays on the game screen are optional (off by default); recordings get
        // their overlays afterwards, from the logged timeline.
        let stats_on = self.game.is_some() && live && !blocked;
        let pad_on = self.game.is_some() && s.pad_enabled && !blocked;
        let show_stats = in_front && stats_on;
        let show_pad = in_front && pad_on;
        self.studio.pad_active.store(show_pad || self.studio.logging_pad, Ordering::Relaxed);

        // Fresh stats 4 times a second, for the live overlay and the recording's timeline.
        if (stats_on || pad_on || recording) && self.studio.last_feed.elapsed() >= Duration::from_millis(250) {
            self.studio.last_feed = Instant::now();
            let stats = self.feed();
            let mut sh = self.studio.shared.lock().unwrap();
            if sh.settings != self.studio.s {
                sh.settings = self.studio.s.clone();
            }
            sh.stats = stats;
            sh.pad_preview = false;
            drop(sh);
            if show_stats {
                ctx.request_repaint_of(stats_id());
            }
            if show_pad {
                ctx.request_repaint_of(pad_id());
            }
        }

        // Keep the windows while a game runs with them switched on (hidden when the game is in
        // the background); create nothing otherwise.
        if !(stats_on || pad_on) {
            if self.studio.windows_alive {
                self.studio.windows_alive = false;
                self.studio.stats_win = OvWin::default();
                self.studio.pad_win = OvWin::default();
            }
            return;
        }
        self.studio.windows_alive = true;

        let builder = |title: &str, size: Vec2| {
            egui::ViewportBuilder::default()
                .with_title(title)
                .with_decorations(false)
                .with_transparent(true)
                .with_mouse_passthrough(true)
                .with_window_level(egui::WindowLevel::AlwaysOnTop)
                .with_taskbar(false)
                .with_resizable(false)
                .with_active(false)
                .with_position([-20000.0, -20000.0])
                .with_inner_size(size)
        };
        let sh = self.studio.shared.clone();
        ctx.show_viewport_deferred(stats_id(), builder(overlay::STATS_TITLE, vec2(220.0, 26.0)), move |ui, _| {
            let (set, st) = {
                let g = sh.lock().unwrap();
                (g.settings.clone(), g.stats.clone())
            };
            let mut size = Vec2::ZERO;
            egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| {
                size = overlay::draw_stats(ui, &set, &st);
            });
            fit(ui.ctx(), size);
        });
        let (sh, pad) = (self.studio.shared.clone(), self.studio.pad.clone());
        ctx.show_viewport_deferred(pad_id(), builder(overlay::PAD_TITLE, overlay::PAD_SIZE), move |ui, _| {
            let (set, preview) = {
                let g = sh.lock().unwrap();
                (g.settings.clone(), g.pad_preview)
            };
            let p = *pad.lock().unwrap();
            egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| {
                overlay::draw_pad(ui, &set, &p, preview);
            });
            fit(ui.ctx(), overlay::PAD_SIZE * set.pad_scale);
        });

        // Place both on the game's screen.
        let mon = game_hwnd
            .and_then(|h| win::monitor_of(h as _))
            .or_else(|| win::monitors().into_iter().find(|m| m.primary));
        let Some(mon) = mon else { return };
        // While recording here, keep them out of the video: it gets its own overlays later.
        let capture_stats = !recording && s.capture_visible;
        let capture_pad = !recording && s.capture_visible;
        let (sa, sdx, sdy) = (s.ov_anchor, s.ov_dx, s.ov_dy);
        let (pa, pdx, pdy) = (s.pad_anchor, s.pad_dx, s.pad_dy);
        if let Some(r) = self.studio.stats_win.find(overlay::STATS_TITLE) {
            let at = show_stats.then(|| overlay::position(&mon.rect, mon.dpi, r.w(), r.h(), sa, sdx, sdy));
            self.studio.stats_win.apply(at, capture_stats, (r.w(), r.h()));
        }
        if let Some(r) = self.studio.pad_win.find(overlay::PAD_TITLE) {
            let at = show_pad.then(|| overlay::position(&mon.rect, mon.dpi, r.w(), r.h(), pa, pdx, pdy));
            self.studio.pad_win.apply(at, capture_pad, (r.w(), r.h()));
        }
    }

    // ------------------------------------------------------------------ benchmark

    pub(super) fn bench_toggle(&mut self) {
        if self.studio.bench.is_some() {
            self.bench_finish();
            return;
        }
        let Some(g) = &self.game else {
            self.studio.toast("Start a game to run a benchmark");
            return;
        };
        g.pm.state.lock().unwrap().record = Some(Vec::with_capacity(60_000));
        self.studio.bench = Some(bench::Running::new(&g.info.title, self.studio.s.bench_seconds));
        let secs = self.studio.s.bench_seconds;
        self.studio.toast(if secs > 0 { format!("Benchmark: {secs} s") } else { "Benchmark started".into() });
    }

    pub(super) fn bench_sample(&mut self) {
        if self.studio.bench.is_none() {
            return;
        }
        let g = self.gpu.lock().unwrap().clone();
        let sample = bench::Sample {
            gpu_load: g.util,
            gpu_temp: g.temp,
            gpu_power: g.power_w,
            gpu_clock: g.clock_mhz,
            vram: g.vram_used_gb,
            cpu_load: self.sys.global_cpu_usage(),
            cpu_temp: self.cpu_temp().map(|t| t.0),
        };
        if let Some(b) = &mut self.studio.bench {
            b.samples.push(sample);
        }
    }

    fn bench_finish(&mut self) {
        let Some(run) = self.studio.bench.take() else { return };
        let frames = self.game.as_ref().and_then(|g| g.pm.state.lock().unwrap().record.take()).unwrap_or_default();
        match bench::summarize(&run, &frames) {
            Some(sum) => {
                self.studio.toast(format!("Avg {:.0} fps · 1% {:.0} · 0.1% {:.0}", sum.avg_fps, sum.low1, sum.low01));
                self.load_history(&run.game);
                bench::save(sum.clone(), frames, run.when.0.clone());
                self.studio.history.insert(0, sum.clone());
                self.studio.result = Some(sum);
                self.studio.show_result = true;
            }
            None => self.studio.toast("Benchmark too short: no frames recorded"),
        }
    }

    fn load_history(&mut self, game: &str) {
        if self.studio.history_for != game {
            self.studio.history = bench::history(game);
            self.studio.history_for = game.to_string();
        }
    }

    // ------------------------------------------------------------------ recording

    fn rec_start(&mut self) {
        self.studio.error = None;
        let Some(g) = &self.game else {
            self.studio.error = Some("Start a game first: recordings capture the game's screen.".into());
            return;
        };
        let s = &self.studio.s;
        let Some(encoder) = recorder::resolve_encoder(&s.rec_encoder) else {
            self.studio.error = Some(if recorder::ffmpeg().is_none() {
                "FFmpeg was not found. Install it with: winget install Gyan.FFmpeg".into()
            } else {
                format!("{} is not available in this FFmpeg build.", recorder::encoder_label(&s.rec_encoder))
            });
            return;
        };
        let hwnd = g.hwnd.map(|h| h as _);
        let mon = hwnd.and_then(win::monitor_of);
        if mon.as_ref().is_some_and(|m| !m.primary) {
            self.studio.error = Some("Recording captures the main screen; move the game there.".into());
            return;
        }
        // Just the game: crop to its client area unless it fills the screen.
        let region = match (hwnd, mon.clone()) {
            (Some(h), Some(m)) if !win::covers_monitor(h) => win::client_rect_screen(h).map(|c| {
                let l = c.left.max(m.rect.left);
                let t = c.top.max(m.rect.top);
                let r = c.right.min(m.rect.right);
                let b = c.bottom.min(m.rect.bottom);
                (l - m.rect.left, t - m.rect.top, (r - l).max(64), (b - t).max(64))
            }),
            _ => None,
        };
        let size = match (region, mon.or_else(|| win::monitors().into_iter().find(|m| m.primary))) {
            (Some((_, _, w, h)), _) => (w & !1, h & !1),
            (None, Some(m)) => (m.rect.w(), m.rect.h()),
            (None, None) => (1920, 1080),
        };
        // With overlays the clean recording goes to Raw; the exporter writes the final video
        // once the game has closed. Without, it is the final video.
        let overlays = s.rec_stats || s.rec_pad;
        let stamp = bench::stamp().0;
        let mut path = recorder::output_path(&g.info.title, &stamp);
        if overlays {
            path = recorder::raw_dir().join(path.file_name().unwrap_or_default());
        }
        let opts = recorder::Options { encoder, fps: s.rec_fps, quality: s.rec_quality, audio: s.rec_audio, region, path: path.clone() };
        let (fps, title, rec_pad) = (s.rec_fps, g.info.title.clone(), s.rec_pad);
        match Recorder::start(opts) {
            Ok(r) => {
                let msg = format!("Recording · {}", recorder::encoder_label(r.encoder));
                self.studio.rec = Some(r);
                if overlays {
                    let pad = rec_pad.then(|| self.studio.pad.clone());
                    self.studio.logging_pad = rec_pad;
                    self.studio.pad_active.store(true, Ordering::Relaxed);
                    match telemetry::Logger::start(telemetry::path_for(&path), size, fps, &title, self.studio.shared.clone(), pad) {
                        Ok(l) => {
                            self.studio.logger = Some(l);
                            self.studio.rec_raw = Some(path);
                        }
                        Err(e) => self.studio.error = Some(format!("Overlays will be missing: {e}")),
                    }
                }
                self.studio.toast(msg);
            }
            Err(e) => self.studio.error = Some(e),
        }
    }

    /// End the timeline and hand the clean recording to the exporter.
    fn rec_finish_timeline(&mut self, video_start: Option<Instant>) {
        self.studio.logging_pad = false;
        if let Some(l) = self.studio.logger.take() {
            l.finish(video_start);
        }
        if let Some(raw) = self.studio.rec_raw.take() {
            export::spawn(&raw);
            self.studio.recordings.0 = Instant::now() - Duration::from_secs(60);
        }
    }

    fn rec_stop(&mut self) {
        if let Some(r) = self.studio.rec.take() {
            let start = r.video_start();
            let exporting = self.studio.rec_raw.is_some();
            let path = r.stop();
            self.rec_finish_timeline(start);
            let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            self.studio.toast(if exporting { "Saved; overlays are added after the game closes".to_string() } else { format!("Saved {name}") });
        }
    }

    /// The dashboard is closing: finish the recording and its timeline before we go.
    pub(super) fn studio_shutdown(&mut self) {
        if self.studio.bench.is_some() {
            self.bench_finish();
        }
        if let Some(r) = self.studio.rec.take() {
            let start = r.video_start();
            r.stop_and_wait();
            self.rec_finish_timeline(start);
        }
    }

    pub(super) fn rec_button(&mut self) {
        if self.studio.rec.is_some() {
            self.rec_stop();
        } else {
            self.studio.rec_dialog = true;
        }
    }

    fn rec_dialog(&mut self, ctx: &egui::Context) {
        let mut open = true;
        let mut start = false;
        let before = self.studio.s.clone();
        egui::Window::new("Start recording")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, vec2(0.0, 0.0))
            .show(ctx, |ui| {
                let s = &mut self.studio.s;
                ui.label("What goes into the video?");
                ui.add_space(4.0);
                ui.checkbox(&mut s.rec_stats, "Performance overlay (FPS and stats)");
                ui.checkbox(&mut s.rec_pad, "Controller overlay");
                ui.checkbox(&mut s.rec_audio, "Game audio (what you hear)");
                ui.add_space(4.0);
                let enc = recorder::resolve_encoder(&s.rec_encoder).map(recorder::encoder_label).unwrap_or("no hardware encoder found");
                ui.label(RichText::new(format!("{enc} · {} fps · quality {}", s.rec_fps, s.rec_quality)).color(DIM));
                ui.label(RichText::new("Nothing is drawn on your game screen. The overlays are added to the video after the game closes.").color(DIM));
                if let Some(e) = &self.studio.error {
                    ui.colored_label(Color32::from_rgb(248, 113, 113), e);
                }
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.button(RichText::new("Start recording").color(Color32::from_rgb(248, 81, 73))).clicked() {
                        start = true;
                    }
                    if ui.button("Cancel").clicked() {
                        self.studio.rec_dialog = false;
                    }
                });
            });
        if self.studio.s != before {
            self.studio.save();
        }
        if !open {
            self.studio.rec_dialog = false;
        }
        if start {
            self.rec_start();
            if self.studio.rec.is_some() {
                self.studio.rec_dialog = false;
            }
        }
    }

    // ------------------------------------------------------------------ windows

    fn result_window(&mut self, ctx: &egui::Context) {
        let Some(r) = self.studio.result.clone() else {
            self.studio.show_result = false;
            return;
        };
        let mut open = true;
        egui::Window::new(format!("Benchmark · {}", r.game))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, vec2(0.0, 0.0))
            .show(ctx, |ui| {
                summary_grid(ui, &r, self.studio.history.get(1));
                ui.add_space(6.0);
                history_table(ui, &self.studio.history);
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.button("Open benchmarks folder").clicked() {
                        open_folder(&bench::dir());
                    }
                    if ui.button("Close").clicked() {
                        self.studio.show_result = false;
                    }
                });
            });
        if !open {
            self.studio.show_result = false;
        }
    }

    fn settings_window(&mut self, ctx: &egui::Context) {
        let before = self.studio.s.clone();
        let mut open = true;
        let screen = ctx.content_rect();
        let size = vec2((screen.width() * 0.62).clamp(520.0, 760.0), (screen.height() * 0.82).clamp(360.0, 640.0));
        egui::Window::new("Settings")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .fixed_size(size)
            .anchor(egui::Align2::CENTER_CENTER, vec2(0.0, 0.0))
            .show(ctx, |ui| {
                ui.horizontal_wrapped(|ui| {
                    for (t, name) in TABS {
                        if ui.selectable_label(self.studio.tab == t, RichText::new(name).size(15.0)).clicked() {
                            self.studio.tab = t;
                        }
                    }
                });
                ui.separator();
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| match self.studio.tab {
                    Tab::Overlay => self.tab_overlay(ui),
                    Tab::Look => self.tab_look(ui),
                    Tab::Controller => self.tab_controller(ui),
                    Tab::Recording => self.tab_recording(ui),
                    Tab::Benchmark => self.tab_benchmark(ui),
                    Tab::Hotkeys => self.tab_hotkeys(ui),
                    Tab::General => self.tab_general(ui),
                });
            });
        if !open {
            self.studio.open = false;
        }
        if self.studio.s != before {
            self.studio.save();
        }
    }

    /// A 16:9 stand-in for the recorded video with the overlays where they will land, plus
    /// the overlay at its real size, so changes can be judged without a game.
    fn video_preview(&mut self, ui: &mut egui::Ui, actual: Option<bool>) {
        let s = self.studio.s.clone();
        video_preview(ui, &s, &mut self.studio.preview_size, actual);
    }

    fn tab_overlay(&mut self, ui: &mut egui::Ui) {
        hint(ui, "FPS and stats on your game screen, in your recordings, or both, with the same look. The live overlay is a separate click-through window; recordings get theirs added after the game closes.");
        self.video_preview(ui, Some(true));
        let ac = self.game.as_ref().and_then(|g| g.features.lock().unwrap().anticheat);
        let s = &mut self.studio.s;
        ui.checkbox(&mut s.ov_enabled, RichText::new(format!("Show the stats overlay live on the game screen ({})", s.hk_overlay)).strong());
        if s.view == View::Auto {
            hint(ui, "With the automatic view it shows when no second screen is connected. Beside the dashboard, use the shortcut to show it.");
        }
        if let Some(ac) = ac.filter(|_| s.ov_enabled && s.block_with_anticheat) {
            ui.colored_label(Color32::from_rgb(250, 176, 5), format!("Hidden in this game: it uses {ac}, and overlays are set to stay off with kernel anti-cheat."));
        }
        ui.checkbox(&mut s.rec_stats, RichText::new("Add the stats overlay to recordings").strong());
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label("Style");
            ui.selectable_value(&mut s.ov_style, OverlayStyle::Bar, "Bar (one line)");
            ui.selectable_value(&mut s.ov_style, OverlayStyle::Panel, "Panel (one stat per row)");
        });
        anchor_picker(ui, "Position", &mut s.ov_anchor);
        ui.add(egui::Slider::new(&mut s.ov_dx, -400.0..=400.0).text("Offset from the edge, sideways"));
        ui.add(egui::Slider::new(&mut s.ov_dy, -400.0..=400.0).text("Offset from the edge, up/down"));
        ui.add(egui::Slider::new(&mut s.ov_scale, 0.5..=3.0).text("Size"));
        ui.add_space(6.0);
        ui.label(RichText::new("Stats to show").strong());
        ui.scope(|ui| stats_list(ui, s));
    }

    fn tab_look(&mut self, ui: &mut egui::Ui) {
        hint(ui, "Colours, bars and graph for both overlays.");
        self.video_preview(ui, Some(true));
        let s = &mut self.studio.s;
        ui.label(RichText::new("Theme").strong());
        ui.horizontal_wrapped(|ui| {
            for t in &overlay::THEMES {
                let sel = s.ov_theme == t.id;
                swatch(ui, t.accent);
                if ui.selectable_label(sel, RichText::new(t.name).color(if sel { t.accent } else { t.text })).clicked() {
                    s.ov_theme = t.id.to_string();
                }
                ui.add_space(8.0);
            }
        });
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let mut custom = s.ov_accent.is_some();
            if ui.checkbox(&mut custom, "Custom accent colour").changed() {
                s.ov_accent = custom.then(|| {
                    let c = overlay::theme(&s.ov_theme).accent;
                    [c.r(), c.g(), c.b()]
                });
            }
            if let Some(c) = &mut s.ov_accent {
                ui.color_edit_button_srgb(c);
            }
        });
        ui.add_space(6.0);
        ui.add(egui::Slider::new(&mut s.ov_opacity, 0.1..=1.0).text("Text opacity"));
        ui.add(egui::Slider::new(&mut s.ov_bg, 0.0..=1.0).text("Background (0 = none)"));
        ui.checkbox(&mut s.ov_outline, "Outline text (reads well on bright scenes)");
        ui.checkbox(&mut s.ov_bars, "Load bars under GPU, CPU, VRAM and RAM");
        let mut graph = s.has(OvItem::Graph);
        if ui.checkbox(&mut graph, "Frame-time graph").changed() {
            s.set_item(OvItem::Graph, graph);
        }
        ui.add_enabled(graph, egui::Slider::new(&mut s.ov_graph_w, 40.0..=400.0).text("Graph width"));
    }

    fn tab_controller(&mut self, ui: &mut egui::Ui) {
        let pad = *self.studio.pad.lock().unwrap();
        hint(ui, "Your controller input drawn into recordings: sticks, triggers and buttons as you press them. Read through XInput, the standard Windows gamepad API. PlayStation controllers show up through Steam Input or DS4Windows.");
        self.video_preview(ui, Some(false));
        let s = &mut self.studio.s;
        ui.checkbox(&mut s.rec_pad, RichText::new("Add the controller overlay to recordings").strong());
        let status = if pad.connected { format!("Controller found (slot {})", pad.slot + 1) } else { "No controller found right now".into() };
        ui.label(RichText::new(status).color(if pad.connected { GOOD } else { DIM }));
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label("Layout");
            ui.selectable_value(&mut s.pad_style, PadStyle::Xbox, "Xbox");
            ui.selectable_value(&mut s.pad_style, PadStyle::PlayStation, "PlayStation");
        });
        anchor_picker(ui, "Position", &mut s.pad_anchor);
        ui.add(egui::Slider::new(&mut s.pad_dx, -400.0..=400.0).text("Offset sideways"));
        ui.add(egui::Slider::new(&mut s.pad_dy, -400.0..=400.0).text("Offset up/down"));
        ui.add(egui::Slider::new(&mut s.pad_scale, 0.5..=3.0).text("Size"));
        ui.add(egui::Slider::new(&mut s.pad_opacity, 0.1..=1.0).text("Opacity"));
        ui.add(egui::Slider::new(&mut s.pad_bg, 0.0..=1.0).text("Background"));
        ui.horizontal(|ui| {
            ui.label("Hide after no input for");
            ui.add(egui::DragValue::new(&mut s.pad_autohide_s).range(0..=600).suffix(" s"));
            ui.label(RichText::new("(0 = always shown)").color(DIM));
        });
        ui.label(RichText::new("Colours follow the theme on the Look tab.").color(DIM));
        ui.add_space(8.0);
        ui.checkbox(&mut s.pad_enabled, "Also show it live on the game screen while playing");
    }

    fn recordings(&mut self) -> Vec<(std::path::PathBuf, String)> {
        if self.studio.recordings.0.elapsed() > Duration::from_secs(2) {
            let mut v: Vec<(std::time::SystemTime, std::path::PathBuf)> = std::fs::read_dir(recorder::raw_dir())
                .map(|rd| {
                    rd.flatten()
                        .filter_map(|e| {
                            let name = e.file_name().to_string_lossy().to_string();
                            let stem = name.strip_suffix(".gsm.tsv")?;
                            let t = e.metadata().and_then(|m| m.modified()).ok()?;
                            Some((t, recorder::raw_dir().join(format!("{stem}.mp4"))))
                        })
                        .collect()
                })
                .unwrap_or_default();
            v.sort_by(|a, b| b.0.cmp(&a.0));
            let list = v
                .into_iter()
                .take(8)
                .map(|(_, p)| {
                    let st = export::read_status(&p).unwrap_or_else(|| "Not exported yet".into());
                    (p, st)
                })
                .collect();
            self.studio.recordings = (Instant::now(), list);
        }
        self.studio.recordings.1.clone()
    }

    fn tab_recording(&mut self, ui: &mut egui::Ui) {
        let have = recorder::available_encoders();
        let ff = recorder::ffmpeg();
        hint(ui, "Records the game's screen with the GPU's own video encoder. While you play only the clean video is recorded, plus a small log of stats and controller input; the overlays are added after the game closes, by a background job that pauses whenever a game is running.");
        match &ff {
            Some(p) => ui.label(RichText::new(format!("FFmpeg: {}", p.display())).color(DIM)),
            None => ui.colored_label(Color32::from_rgb(250, 176, 5), "FFmpeg not found. Install it with: winget install Gyan.FFmpeg"),
        };
        ui.add_space(6.0);
        let s = &mut self.studio.s;
        egui::ComboBox::from_label("Video encoder")
            .selected_text(recorder::encoder_label(&s.rec_encoder))
            .width(260.0)
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut s.rec_encoder, "auto".to_string(), recorder::encoder_label("auto"));
                for (id, label, _) in recorder::ENCODERS {
                    let ok = have.contains(&id);
                    ui.add_enabled_ui(ok, |ui| {
                        ui.selectable_value(&mut s.rec_encoder, id.to_string(), if ok { label.to_string() } else { format!("{label} (not available)") });
                    });
                }
            });
        if let Some(e) = recorder::resolve_encoder(&s.rec_encoder) {
            let note = if recorder::crosses_gpus(e) {
                "This encoder is on a different GPU from the screen, so frames are copied through system memory while recording: more CPU work."
            } else {
                "Same GPU as the screen: while recording, frames never leave the GPU."
            };
            ui.label(RichText::new(format!("Using {}. {note}", recorder::encoder_label(e))).color(DIM));
        }
        ui.horizontal(|ui| {
            ui.label("Frame rate");
            for f in FPS_CHOICES {
                ui.selectable_value(&mut s.rec_fps, f, format!("{f}"));
            }
        });
        ui.add(egui::Slider::new(&mut s.rec_quality, 16..=34).text("Quality level (lower = sharper, bigger files)"));
        ui.checkbox(&mut s.rec_audio, "Record game audio (everything you hear)");
        ui.add_space(6.0);
        ui.label(RichText::new("Overlays added to the video").strong());
        ui.checkbox(&mut s.rec_stats, "Stats overlay (set up on the Overlay and Look tabs)");
        ui.checkbox(&mut s.rec_pad, "Controller overlay (set up on the Controller tab)");
        ui.checkbox(&mut s.rec_ask, "Ask before each recording, even from the hotkey");
        ui.label(RichText::new("Records the main screen. A windowed game is cropped to its window.").color(DIM));
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let label = if self.studio.rec.is_some() { "Stop recording" } else { "Start recording" };
            if ui.button(label).clicked() {
                if self.studio.rec.is_some() {
                    self.rec_stop();
                } else {
                    self.rec_start();
                }
            }
            if ui.button("Open videos folder").clicked() {
                let _ = std::fs::create_dir_all(recorder::videos_dir());
                open_folder(&recorder::videos_dir());
            }
        });
        if let Some(e) = &self.studio.error {
            ui.colored_label(Color32::from_rgb(248, 113, 113), e);
        }
        let list = self.recordings();
        if !list.is_empty() {
            ui.add_space(10.0);
            ui.label(RichText::new("Recent recordings").strong());
            hint(ui, "Export again to redo the overlays with your current settings. The clean recordings are kept in the Raw folder.");
            egui::Grid::new("recs").num_columns(3).striped(true).spacing([12.0, 4.0]).show(ui, |ui| {
                for (raw, status) in list {
                    let name = raw.file_stem().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                    ui.label(name);
                    let busy = status.starts_with("Adding") || status.starts_with("Waiting") || status.starts_with("Paused");
                    let short = if status.starts_with("Done") { "Ready".to_string() } else { status.clone() };
                    ui.label(RichText::new(short).color(if status.starts_with("Failed") { Color32::from_rgb(248, 113, 113) } else { DIM })).on_hover_text(&status);
                    ui.horizontal(|ui| {
                        if ui.add_enabled(!busy && raw.is_file(), egui::Button::new("Export again")).clicked() {
                            export::spawn(&raw);
                            self.studio.recordings.0 = Instant::now() - Duration::from_secs(60);
                        }
                        let done = export::final_path(&raw);
                        if ui.add_enabled(done.is_file(), egui::Button::new("Play")).clicked() {
                            let _ = std::process::Command::new("explorer.exe").arg(&done).spawn();
                        }
                    });
                    ui.end_row();
                }
            });
        }
    }

    fn tab_benchmark(&mut self, ui: &mut egui::Ui) {
        hint(ui, "Records every frame for a set time, then shows average fps, 1% and 0.1% lows, stutters, temperatures and power, and compares them with earlier runs of the same game.");
        ui.horizontal(|ui| {
            ui.label("Length");
            for secs in BENCH_CHOICES {
                let label = if secs == 0 { "Until stopped".to_string() } else { format!("{secs} s") };
                ui.selectable_value(&mut self.studio.s.bench_seconds, secs, label);
            }
        });
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let label = match self.studio.benchmarking() {
                Some(t) => format!("Stop benchmark ({:.0} s)", t),
                None => "Start benchmark".into(),
            };
            if ui.add_enabled(self.game.is_some() || self.studio.bench.is_some(), egui::Button::new(label)).clicked() {
                self.bench_toggle();
            }
            if ui.button("Open benchmarks folder").clicked() {
                let _ = std::fs::create_dir_all(bench::dir());
                open_folder(&bench::dir());
            }
        });
        if self.game.is_none() {
            ui.label(RichText::new("Start a game to run a benchmark.").color(DIM));
        }
        if let Some(g) = &self.game {
            let title = g.info.title.clone();
            self.load_history(&title);
        }
        if let Some(r) = self.studio.result.clone() {
            ui.add_space(8.0);
            ui.label(RichText::new(format!("Last run · {} · {}", r.game, r.when)).strong());
            summary_grid(ui, &r, self.studio.history.get(1));
        }
        if !self.studio.history.is_empty() {
            ui.add_space(8.0);
            history_table(ui, &self.studio.history);
        }
    }

    fn tab_hotkeys(&mut self, ui: &mut egui::Ui) {
        hint(ui, "System-wide hotkeys registered with Windows; the game still receives the keys. Choose a combination no other app uses.");
        let ok = *self.studio.hk.ok.lock().unwrap();
        let owns = self.studio.hotkeys;
        let s = &mut self.studio.s;
        egui::Grid::new("hk").num_columns(3).spacing([16.0, 8.0]).show(ui, |ui| {
            let rows: [(&str, &mut String); 4] = [
                ("Show or hide the performance overlay", &mut s.hk_overlay),
                ("Show or hide the controller overlay", &mut s.hk_pad),
                ("Start or stop a benchmark", &mut s.hk_bench),
                ("Start or stop recording", &mut s.hk_record),
            ];
            for (i, (label, key)) in rows.into_iter().enumerate() {
                ui.label(label);
                egui::ComboBox::from_id_salt(("hk", i)).selected_text(key.as_str()).width(150.0).show_ui(ui, |ui| {
                    for c in HOTKEY_CHOICES {
                        ui.selectable_value(key, c.to_string(), c);
                    }
                });
                if !owns {
                    ui.colored_label(DIM, "active while a game runs");
                } else if ok[i] {
                    ui.colored_label(GOOD, "ready");
                } else {
                    ui.colored_label(Color32::from_rgb(250, 176, 5), "in use by another app");
                }
                ui.end_row();
            }
        });
    }

    fn tab_general(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Stats view").strong());
        ui.horizontal(|ui| {
            ui.label(self.studio.s.view.label());
            if ui.button("Change…").clicked() {
                if let Ok(exe) = std::env::current_exe() {
                    let _ = std::process::Command::new(exe).arg("--setup").spawn();
                }
                self.studio.open = false;
            }
        });
        ui.add_space(8.0);
        let s = &mut self.studio.s;
        ui.label(RichText::new("Background watcher").strong());
        if ui.checkbox(&mut s.watch, "Open by itself when a game starts").changed() {
            s.save(); // first, so a new watcher reads the new choice
            crate::autostart::set(s.watch);
        }
        hint(ui, super::setup::WATCHER_NOTE);
        ui.add_space(8.0);
        ui.label(RichText::new("Dashboard screen").strong());
        hint(ui, "The dashboard opens only when there is a second screen, and never on the main screen. A phone or tablet used as a Windows display (GlideX, spacedesk and the like) counts as a screen.");
        let mons = win::monitors();
        ui.radio_value(&mut s.dash_screen, "auto".to_string(), "Automatic (first screen that is not the main one)");
        for (i, m) in mons.iter().enumerate() {
            let label = format!("Screen {} · {}×{}{}", i + 1, m.rect.w(), m.rect.h(), if m.primary { " · main screen" } else { "" });
            ui.add_enabled_ui(!m.primary, |ui| {
                ui.radio_value(&mut s.dash_screen, i.to_string(), label);
            });
        }
        ui.add_space(8.0);
        ui.label(RichText::new("Capture and anti-cheat").strong());
        ui.checkbox(&mut s.capture_visible, "Overlays show in screenshots and other recorders (OBS window capture) when not recording here");
        ui.checkbox(&mut s.block_with_anticheat, "Keep overlays off in games with kernel anti-cheat (Vanguard, EAC, BattlEye, …)");
        if let Some(ac) = self.game.as_ref().and_then(|g| g.features.lock().unwrap().anticheat) {
            ui.label(RichText::new(format!("This game ships {ac}.")).color(C_FPS));
        }
        hint(ui, "Nothing here reads or changes game memory, injects code or hooks the game: the overlays are separate windows, stats come from PresentMon, NVML and Windows, and recording uses Windows screen capture.");
    }
}

/// Make a deferred viewport match the size its content needs.
fn fit(ctx: &egui::Context, size: Vec2) {
    let want = vec2(size.x.ceil() + 2.0, size.y.ceil() + 2.0);
    let cur = ctx.input(|i| i.viewport().inner_rect.map(|r| r.size()));
    if cur.is_none_or(|c| (c - want).length() > 1.0) {
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(want));
    }
}

fn hint(ui: &mut egui::Ui, s: &str) {
    ui.label(RichText::new(s).color(DIM));
    ui.add_space(4.0);
}

/// A 3×3 grid standing for the screen: click a cell to anchor the overlay there.
/// The stats list: tick what to show, drag the handle (or use the arrows) to set the order.
/// Shown stats come first, in the order the overlay draws them.
pub(super) fn stats_list(ui: &mut egui::Ui, s: &mut Settings) {
    const ROW: f32 = 27.0;
    let w = ui.available_width().min(420.0);
    let top = ui.cursor().top();
    let shown = s.ov_items.clone();
    let mut moved = None;
    let mut toggled = None;
    let hidden = OV_ITEMS.into_iter().filter(|i| !shown.contains(i));
    ui.spacing_mut().item_spacing.y = 0.0;
    for (i, item) in shown.iter().copied().chain(hidden).enumerate() {
        let on = i < shown.len();
        let (row, _) = ui.allocate_exact_size(vec2(w, ROW), egui::Sense::hover());
        let handle = egui::Rect::from_min_size(row.min, vec2(24.0, ROW));
        if on {
            let h = ui.interact(handle, ui.id().with(("stat-handle", item.id())), egui::Sense::drag()).on_hover_cursor(egui::CursorIcon::Grab);
            if h.dragged() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                ui.painter().rect_filled(row, 4.0, C_FPS.gamma_multiply(0.18));
                if let Some(p) = h.interact_pointer_pos() {
                    let to = (((p.y - top) / ROW).floor().max(0.0) as usize).min(shown.len() - 1);
                    if to != i {
                        moved = Some((i, to));
                    }
                }
            }
            let c = if h.hovered() || h.dragged() { C_FPS } else { DIM };
            for d in [-4.0, 0.0, 4.0] {
                let m = handle.center() + vec2(0.0, d);
                ui.painter().line_segment([m - vec2(6.0, 0.0), m + vec2(6.0, 0.0)], egui::Stroke::new(1.5, c));
            }
        }
        let mut tick = on;
        let mid = egui::Rect::from_min_max(row.min + vec2(28.0, 0.0), row.max - vec2(64.0, 0.0));
        let mut c = ui.new_child(egui::UiBuilder::new().max_rect(mid).id_salt(("stat", item.id())).layout(egui::Layout::left_to_right(egui::Align::Center)));
        if c.checkbox(&mut tick, item.label()).changed() {
            toggled = Some((item, tick));
        }
        if on {
            let end = egui::Rect::from_min_max(egui::pos2(row.right() - 60.0, row.top()), row.max);
            let mut c = ui.new_child(egui::UiBuilder::new().max_rect(end).id_salt(("stat-move", item.id())).layout(egui::Layout::left_to_right(egui::Align::Center)));
            c.spacing_mut().item_spacing.x = 4.0;
            if arrow(&mut c, i > 0, true).clicked() {
                moved = Some((i, i - 1));
            }
            if arrow(&mut c, i + 1 < shown.len(), false).clicked() {
                moved = Some((i, i + 1));
            }
        }
    }
    if let Some((a, b)) = moved {
        s.move_item(a, b);
    }
    if let Some((item, on)) = toggled {
        s.set_item(item, on);
    }
}

/// A small up or down button. Drawn, because the bundled font has no such arrows.
fn arrow(ui: &mut egui::Ui, enabled: bool, up: bool) -> egui::Response {
    let r = ui.add_enabled(enabled, egui::Button::new("").min_size(vec2(24.0, 18.0)));
    let d = if up { -1.0 } else { 1.0 };
    let c = if enabled { ui.visuals().text_color() } else { DIM.gamma_multiply(0.4) };
    let m = r.rect.center();
    let tri = vec![m + vec2(-4.5, -2.5 * d), m + vec2(4.5, -2.5 * d), m + vec2(0.0, 3.0 * d)];
    ui.painter().add(egui::Shape::convex_polygon(tri, c, egui::Stroke::NONE));
    r.on_hover_text(if up { "Move earlier" } else { "Move later" })
}

pub(super) fn anchor_picker(ui: &mut egui::Ui, label: &str, a: &mut Anchor) {
    ui.horizontal(|ui| {
        ui.label(label);
        let (cell, gap) = (16.0, 3.0);
        let (rect, _) = ui.allocate_exact_size(vec2(cell * 3.0 + gap * 2.0, cell * 3.0 + gap * 2.0) * vec2(1.6, 1.0), egui::Sense::hover());
        let p = ui.painter().clone();
        p.rect_stroke(rect.expand(2.0), 4.0, egui::Stroke::new(1.0, DIM.gamma_multiply(0.5)), egui::StrokeKind::Outside);
        let cw = (rect.width() - gap * 2.0) / 3.0;
        for (i, x) in Anchor::ALL.iter().enumerate() {
            let (col, row) = ((i % 3) as f32, (i / 3) as f32);
            let r = egui::Rect::from_min_size(rect.min + vec2(col * (cw + gap), row * (cell + gap)), vec2(cw, cell));
            let resp = ui.interact(r, ui.scope_id().with((label, i)), egui::Sense::click()).on_hover_text(x.label());
            let c = if *a == *x {
                C_FPS
            } else if resp.hovered() {
                DIM
            } else {
                DIM.gamma_multiply(0.35)
            };
            p.rect_filled(r, 3.0, c);
            if resp.clicked() {
                *a = *x;
            }
        }
        ui.label(RichText::new(a.label()).color(DIM));
    });
}

/// Controller state for previews: A and RB pressed, a trigger half down, sticks moved.
fn sample_pad() -> Pad {
    Pad {
        connected: true,
        buttons: controller::A | controller::RSHOULDER,
        rt: 170,
        lx: 15000,
        ly: 18000,
        rx: -9000,
        ry: -4000,
        ..Default::default()
    }
}

/// A small filled square in a colour, for theme swatches.
pub(super) fn swatch(ui: &mut egui::Ui, c: Color32) {
    let (r, _) = ui.allocate_exact_size(vec2(14.0, 14.0), egui::Sense::hover());
    ui.painter().rect_filled(r, 3.0, c);
}

fn delta(now: f32, before: Option<f32>, higher_is_better: bool) -> RichText {
    match before {
        Some(b) if b > 0.0 => {
            let d = (now - b) / b * 100.0;
            let good = (d >= 0.0) == higher_is_better;
            let c = if d.abs() < 1.0 { DIM } else if good { GOOD } else { Color32::from_rgb(248, 113, 113) };
            RichText::new(format!("{:+.1}%", d)).color(c)
        }
        _ => RichText::new(""),
    }
}

fn summary_grid(ui: &mut egui::Ui, r: &Summary, prev: Option<&Summary>) {
    egui::Grid::new("bench-sum").num_columns(3).spacing([18.0, 3.0]).show(ui, |ui| {
        let mut row = |name: &str, v: String, d: RichText| {
            ui.label(RichText::new(name).color(DIM));
            ui.label(RichText::new(v).monospace().size(15.0));
            ui.label(d);
            ui.end_row();
        };
        row("Average", format!("{:.1} fps", r.avg_fps), delta(r.avg_fps, prev.map(|p| p.avg_fps), true));
        row("1% low", format!("{:.1} fps", r.low1), delta(r.low1, prev.map(|p| p.low1), true));
        row("0.1% low", format!("{:.1} fps", r.low01), delta(r.low01, prev.map(|p| p.low01), true));
        if let (Some(b), Some(m)) = (r.base_fps, r.multiplier) {
            row("Rendered (frame gen)", format!("{b:.1} fps · ×{m:.1}"), RichText::new(""));
        }
        row("Frame time median / p99", format!("{:.2} / {:.2} ms", r.median_ms, r.p99_ms), RichText::new(""));
        row("Worst frame", format!("{:.1} ms", r.max_ms), RichText::new(""));
        row("Stutters", r.stutters.to_string(), RichText::new(""));
        row("GPU", format!("{:.0}% · max {:.0}°C · {:.0} W · {:.0} MHz", r.gpu_load, r.gpu_temp_max, r.gpu_power, r.gpu_clock), RichText::new(""));
        row("VRAM peak", format!("{:.1} GB", r.vram_max), RichText::new(""));
        let ct = r.cpu_temp_max.map(|t| format!(" · max {t:.0}°C")).unwrap_or_default();
        row("CPU", format!("{:.0}%{ct}", r.cpu_load), RichText::new(""));
        if let Some(l) = r.latency_ms {
            row("Display latency", format!("{l:.1} ms"), RichText::new(""));
        }
        row("Length", format!("{:.0} s · {} frames", r.seconds, r.frames), RichText::new(""));
    });
}

fn history_table(ui: &mut egui::Ui, h: &[Summary]) {
    ui.label(RichText::new("Earlier runs").strong());
    egui::Grid::new("bench-hist").num_columns(5).striped(true).spacing([16.0, 3.0]).show(ui, |ui| {
        for t in ["When", "Avg", "1%", "0.1%", "Stutters"] {
            ui.label(RichText::new(t).color(DIM));
        }
        ui.end_row();
        for r in h.iter().take(12) {
            ui.label(&r.when);
            ui.label(RichText::new(format!("{:.0}", r.avg_fps)).monospace());
            ui.label(RichText::new(format!("{:.0}", r.low1)).monospace());
            ui.label(RichText::new(format!("{:.0}", r.low01)).monospace());
            ui.label(RichText::new(r.stutters.to_string()).monospace());
            ui.end_row();
        }
    });
}

fn open_folder(p: &std::path::Path) {
    let _ = std::process::Command::new("explorer.exe").arg(p).spawn();
}

/// Draw `s` as it will look in a 1080p picture; `actual` adds the stats (true) or controller
/// (false) overlay at real size below. `preview_size` remembers the bar's size between frames.
pub(super) fn video_preview(ui: &mut egui::Ui, s: &Settings, preview_size: &mut Vec2, actual: Option<bool>) {
    let w = ui.available_width().min(560.0);
    let h = w * 9.0 / 16.0;
    let (rect, _) = ui.allocate_exact_size(vec2(w, h), egui::Sense::hover());
    let p = ui.painter_at(rect);
    let ground = rect.top() + h * 0.62;
    p.rect_filled(egui::Rect::from_min_max(rect.min, egui::pos2(rect.right(), ground)), 0.0, Color32::from_rgb(52, 78, 112));
    p.rect_filled(egui::Rect::from_min_max(egui::pos2(rect.left(), ground), rect.max), 0.0, Color32::from_rgb(44, 58, 40));
    p.circle_filled(egui::pos2(rect.left() + w * 0.7, rect.top() + h * 0.3), h * 0.09, Color32::from_rgb(250, 214, 140));
    p.text(rect.center_bottom() - vec2(0.0, 8.0), egui::Align2::CENTER_BOTTOM, "Preview of the recorded video", egui::FontId::proportional(11.0), Color32::from_white_alpha(110));
    let f = w / 1920.0;
    let video = win::Rect { left: 0, top: 0, right: 1920, bottom: 1080 };
    let sample = Stats { preview: true, gpu_power: 95.0, gpu_clock: 2370.0, latency: Some(18.4), frametime: Some(6.9), clock: "20:45".into(), ..Default::default() };
    let pad = sample_pad();
    if s.rec_stats {
        let mut small = s.clone();
        small.ov_scale *= f;
        let size = *preview_size;
        let (x, y) = overlay::position(&video, 96, (size.x / f) as i32, (size.y / f) as i32, s.ov_anchor, s.ov_dx, s.ov_dy);
        let r = egui::Rect::from_min_size(rect.min + vec2(x as f32 * f, y as f32 * f), size);
        *preview_size = overlay::draw_stats(&mut ui.new_child(egui::UiBuilder::new().max_rect(r)), &small, &sample);
    }
    if s.rec_pad {
        let mut small = s.clone();
        small.pad_scale *= f;
        let size = overlay::PAD_SIZE * small.pad_scale;
        let (x, y) = overlay::position(&video, 96, (size.x / f) as i32, (size.y / f) as i32, s.pad_anchor, s.pad_dx, s.pad_dy);
        let r = egui::Rect::from_min_size(rect.min + vec2(x as f32 * f, y as f32 * f), size);
        overlay::draw_pad(&mut ui.new_child(egui::UiBuilder::new().max_rect(r)), &small, &pad, true);
    }
    // Real size (as in a 1080p video).
    if let Some(stats) = actual {
        ui.add_space(6.0);
        let full = if stats { *preview_size / f.max(0.01) } else { overlay::PAD_SIZE * s.pad_scale };
        // A long bar is shrunk to fit, so every stat can be seen.
        let z = if stats { ((ui.available_width() - 8.0) / full.x.max(1.0)).min(1.0) } else { 1.0 };
        let size = full * z;
        ui.label(RichText::new(if z < 1.0 { "Close-up (shrunk to fit)" } else { "Actual size in a 1080p video" }).color(DIM));
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), size.y.min(420.0) + 8.0), egui::Sense::hover());
        ui.painter().rect_filled(r, 4.0, Color32::from_rgb(52, 78, 112));
        let inner = egui::Rect::from_min_size(r.min + vec2(4.0, 4.0), size);
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner));
        if stats {
            let fit = Settings { ov_scale: s.ov_scale * z, ..s.clone() };
            overlay::draw_stats(&mut child, &fit, &sample);
        } else {
            overlay::draw_pad(&mut child, &s, &pad, true);
        }
    }
    ui.add_space(8.0);
}
