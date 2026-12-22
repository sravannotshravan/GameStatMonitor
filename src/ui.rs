//! The dark, full-screen stats dashboard for the second screen.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui::{self, Align2, Color32, CornerRadius, FontId, Mesh, Pos2, Rect, Shape, Stroke, StrokeKind, Vec2, pos2, vec2};
use sysinfo::{CpuRefreshKind, MemoryRefreshKind, Networks, RefreshKind, System};

use crate::game::{self, Features, GameInfo};
use crate::gpus::Brand;
use crate::layout::{Layout, Pane};
use crate::sources::{self, GpuSample, PresentMon};
use crate::win;

pub mod setup;
mod studio;

pub const TITLE: &str = "Game Stat Monitor";
const SETTINGS_TITLE: &str = "Game Stat Monitor settings";

/// What this process shows.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Surface {
    /// The dashboard, full screen on the second screen.
    Dashboard,
    /// Only the overlays; the main window stays tiny and off screen.
    Overlay,
    /// Only the settings page, in a normal window.
    Settings,
}

const BG: Color32 = Color32::from_rgb(8, 10, 13);
const PANEL: Color32 = Color32::from_rgb(17, 20, 25);
const EDGE: Color32 = Color32::from_rgb(32, 37, 45);
const TEXT: Color32 = Color32::from_rgb(232, 236, 241);
const DIM: Color32 = Color32::from_rgb(120, 128, 140);
const FAINT: Color32 = Color32::from_rgb(60, 66, 76);
const GOOD: Color32 = Color32::from_rgb(74, 222, 128);

const C_FPS: Color32 = Color32::from_rgb(56, 189, 248);
const C_GPU: Color32 = Color32::from_rgb(118, 185, 0);
const C_CPU: Color32 = Color32::from_rgb(255, 138, 61);
const C_MEM: Color32 = Color32::from_rgb(167, 139, 250);
const C_LAT: Color32 = Color32::from_rgb(250, 204, 21);
const C_NET: Color32 = Color32::from_rgb(45, 212, 191);
const C_PWR: Color32 = Color32::from_rgb(244, 114, 182);
const C_ACPI: Color32 = Color32::from_rgb(96, 165, 250);

const HISTORY: usize = 240; // 60 s at 4 Hz

#[derive(Default)]
struct Hist(VecDeque<f32>);
impl Hist {
    fn push(&mut self, v: f32) {
        self.0.push_back(v);
        if self.0.len() > HISTORY {
            self.0.pop_front();
        }
    }
    fn max(&self) -> f32 {
        self.0.iter().copied().fold(0.0, f32::max)
    }
}

#[derive(Default)]
struct Histories {
    fps: Hist,
    gpu: Hist,
    gpu_temp: Hist,
    gpu_power: Hist,
    vram: Hist,
    cpu: Hist,
    cpu_temp: Hist,
    acpi_temp: Hist,
    ram: Hist,
    latency: Hist,
    net_down: Hist,
    net_up: Hist,
    gpu_clock: Hist,
}

struct Game {
    info: GameInfo,
    icon: Option<egui::TextureHandle>,
    features: Arc<Mutex<Features>>,
    pm: PresentMon,
    cpu_prev: Option<(u64, Instant)>,
    hwnd: Option<isize>,
}

pub struct App {
    surface: Surface,
    fixed_pid: Option<u32>,
    game: Option<Game>,
    last_detect: Instant,
    gpu: Arc<Mutex<GpuSample>>,
    /// Tells the GPU poller which process to follow; 0 = none.
    gpu_pid: Arc<AtomicU32>,
    gpu_name: String,
    cpu_name: String,
    logos: Logos,
    thermal: Arc<Mutex<Vec<(String, f32)>>>,
    sys: System,
    nets: Networks,
    last_sample: Instant,
    h: Histories,
    rtss_on: bool,
    ab_on: bool,
    rtss_fps: Option<f32>,
    rtss_ft: Option<f32>,
    rtss_api: Option<&'static str>,
    cpu_temp_ab: Option<f32>,
    lhm: Arc<Mutex<sources::LhmTemps>>,
    cpu_power: Option<f32>,
    ab_temps: Vec<(String, f32)>,
    cores: Vec<f32>,
    cpu_freq: u64,
    ram_used: f32,
    ram_total: f32,
    game_ram: f32,
    game_cpu: f32,
    net: (f32, f32),
    my_hwnd: isize,
    placed_at: Option<Instant>,
    thumb: Option<win::Thumbnail>,
    session_start: Instant,
    layout: Layout,
    lossless: bool,
    lossless_at: Instant,
    editing: bool,
    dragging: Option<Pane>,
    close_now: bool,
    studio: studio::Studio,
}

impl App {
    fn new(fixed_pid: Option<u32>, surface: Surface, ctx: &egui::Context) -> Self {
        let sys = System::new_with_specifics(
            RefreshKind::nothing().with_cpu(CpuRefreshKind::everything()).with_memory(MemoryRefreshKind::everything()),
        )
        .unwrap_or_else(|_| System::new().expect("sysinfo"));
        let lhm = sources::spawn_lhm_poller();
        let gpu_pid = Arc::new(AtomicU32::new(0));
        let cpu_name = sys.cpus().first().map(|c| c.brand().trim().to_string()).unwrap_or_default();
        App {
            surface,
            fixed_pid,
            game: None,
            last_detect: Instant::now() - Duration::from_secs(10),
            gpu: sources::spawn_gpu_poller(gpu_pid.clone()),
            gpu_pid,
            gpu_name: String::new(),
            cpu_name,
            logos: Logos::new(ctx),
            thermal: sources::spawn_thermal_poller(lhm.clone()),
            lhm,
            sys,
            nets: Networks::new_with_refreshed_list().expect("networks"),
            last_sample: Instant::now() - Duration::from_secs(1),
            h: Histories::default(),
            rtss_on: false,
            ab_on: false,
            rtss_fps: None,
            rtss_ft: None,
            rtss_api: None,
            cpu_temp_ab: None,
            cpu_power: None,
            ab_temps: Vec::new(),
            cores: Vec::new(),
            cpu_freq: 0,
            ram_used: 0.0,
            ram_total: 0.0,
            game_ram: 0.0,
            game_cpu: 0.0,
            net: (0.0, 0.0),
            my_hwnd: 0,
            placed_at: None,
            thumb: None,
            session_start: Instant::now(),
            layout: Layout::load(),
            lossless: false,
            lossless_at: Instant::now() - Duration::from_secs(60),
            editing: false,
            dragging: None,
            close_now: false,
            studio: studio::Studio::new(ctx, surface != Surface::Settings),
        }
    }

    fn place(&mut self) {
        if self.surface == Surface::Settings {
            return;
        }
        if self.my_hwnd == 0 {
            self.my_hwnd = win::find_window(TITLE) as isize;
        }
        if self.my_hwnd == 0 {
            return;
        }
        if self.surface == Surface::Overlay {
            win::fix_overlay_style(self.my_hwnd as _); // keeps it out of Alt+Tab
            return;
        }
        if self.placed_at.is_some_and(|t| t.elapsed() < Duration::from_secs(3)) {
            return;
        }
        self.placed_at = Some(Instant::now());
        match win::target_monitor() {
            Some(m) => {
                let hwnd = self.my_hwnd as _;
                if win::window_rect(hwnd) != Some(m.rect) {
                    win::place_window(hwnd, m.rect);
                }
            }
            None if win::dev_any_screen() => {}
            // Second screen unplugged: close rather than land on top of the game.
            None => self.close_now = true,
        }
    }

    fn update_game(&mut self, ctx: &egui::Context, rtss: Option<&[sources::RtssApp]>) {
        if let Some(g) = &self.game {
            if !win::process_alive(g.info.pid) {
                self.game = None;
                self.thumb = None;
                self.session_start = Instant::now();
            }
        }
        if self.game.is_none() && self.last_detect.elapsed() > Duration::from_secs(2) {
            self.last_detect = Instant::now();
            let pid = match self.fixed_pid {
                Some(p) if win::process_alive(p) => Some(p),
                _ => game::detect(rtss),
            };
            if let Some(info) = pid.and_then(game::info) {
                let icon = win::exe_icon_rgba(&info.icon_exe, 256).map(|(w, h, px)| {
                    ctx.load_texture("game-icon", egui::ColorImage::from_rgba_unmultiplied([w, h], &px), egui::TextureOptions::LINEAR)
                });
                // File-only scan (exe imports + install folder) off the UI thread.
                let features = Arc::new(Mutex::new(Features::default()));
                let (fs, exe) = (features.clone(), info.exe.clone());
                std::thread::spawn(move || {
                    win::background_thread();
                    *fs.lock().unwrap() = game::scan(&exe)
                });
                let pm = PresentMon::start(info.pid);
                self.session_start = Instant::now();
                self.h = Histories::default();
                self.game = Some(Game { info, icon, features, pm, cpu_prev: None, hwnd: None });
            }
        }
        if let Some(g) = &mut self.game {
            let current = win::main_window(g.info.pid).map(|h| h as isize);
            if current != g.hwnd {
                g.hwnd = current;
                self.thumb = None;
            }
        }
    }

    fn acpi_temp(&self) -> Option<f32> {
        self.thermal.lock().unwrap().iter().map(|t| t.1).reduce(f32::max)
    }

    /// CPU temperature: Afterburner's sensor if present, else the hottest ACPI thermal zone.
    fn cpu_temp(&self) -> Option<(f32, &'static str)> {
        self.lhm_cpu()
            .map(|t| (t, "LibreHardwareMonitor"))
            .or_else(|| self.cpu_temp_ab.map(|t| (t, "Afterburner")))
            .or_else(|| self.acpi_temp().map(|t| (t, "ACPI zone")))
    }

    fn lhm_cpu(&self) -> Option<f32> {
        self.lhm.lock().unwrap().cpu
    }

    /// A real CPU sensor (LHM or Afterburner), not the chassis zone.
    fn cpu_sensor(&self) -> Option<f32> {
        self.lhm_cpu().or(self.cpu_temp_ab)
    }

    fn sample(&mut self, rtss: Option<&[sources::RtssApp]>) {
        self.rtss_on = rtss.is_some();
        let ab = sources::read_afterburner();
        self.ab_on = ab.is_some();
        self.cpu_temp_ab = ab.as_deref().and_then(sources::afterburner_cpu_temp);
        self.cpu_power = ab.as_deref().and_then(sources::afterburner_cpu_power);
        self.ab_temps = ab.as_deref().map(sources::afterburner_temps).unwrap_or_default();

        let gpid = self.game.as_ref().map(|g| g.info.pid);
        self.gpu_pid.store(gpid.unwrap_or(0), Ordering::Relaxed);
        let app = gpid.and_then(|p| rtss?.iter().find(|a| a.pid == p).cloned());
        self.rtss_fps = app.as_ref().map(|a| a.fps).filter(|f| *f > 0.0);
        self.rtss_ft = app.as_ref().map(|a| a.frametime_ms).filter(|f| *f > 0.0);
        self.rtss_api = app.as_ref().and_then(|a| a.api);

        self.sys.refresh_cpu_usage();
        self.sys.refresh_cpu_frequency();
        self.sys.refresh_memory();
        self.cores = self.sys.cpus().iter().map(|c| c.usage()).collect();
        self.cpu_freq = self.sys.cpus().iter().map(|c| c.frequency()).max().unwrap_or(0);
        self.ram_used = self.sys.used_memory() as f32 / 1073741824.0;
        self.ram_total = self.sys.total_memory() as f32 / 1073741824.0;
        // Game CPU/RAM with the limited-information right only (no memory reads).
        let ncores = self.cores.len().max(1) as f32;
        if let Some(g) = &mut self.game {
            if let Some((cpu, ram)) = win::process_usage(g.info.pid) {
                if let Some((prev, at)) = g.cpu_prev {
                    let wall = at.elapsed().as_secs_f32().max(0.05) * 1e7;
                    self.game_cpu = (cpu.saturating_sub(prev) as f32 / wall / ncores * 100.0).clamp(0.0, 100.0);
                }
                g.cpu_prev = Some((cpu, Instant::now()));
                self.game_ram = ram as f32 / 1073741824.0;
            }
        }
        if self.lossless_at.elapsed() > Duration::from_secs(5) {
            self.lossless_at = Instant::now();
            self.lossless = game::lossless_scaling_running();
        }
        let dt = self.last_sample.elapsed().as_secs_f32().max(0.05);
        self.nets.refresh(true);
        let (rx, tx) = self.nets.iter().fold((0u64, 0u64), |(r, t), (_, n)| (r + n.received(), t + n.transmitted()));
        self.net = (rx as f32 * 8.0 / dt / 1e6, tx as f32 * 8.0 / dt / 1e6);
        self.last_sample = Instant::now();

        let g = self.gpu.lock().unwrap().clone();
        let fps = self.fps_stats().map(|s| s.0).or(self.rtss_fps).unwrap_or(0.0);
        let lat = self.latency().unwrap_or(0.0);
        let cpu_t = self.cpu_temp().map(|t| t.0).unwrap_or(0.0);
        let acpi = self.acpi_temp().unwrap_or(0.0);
        let h = &mut self.h;
        if self.gpu_name != g.name {
            // The game runs on another GPU: don't join two cards' readings in one line.
            self.gpu_name = g.name.clone();
            (h.gpu, h.gpu_temp, h.gpu_power, h.gpu_clock, h.vram) = Default::default();
        }
        h.fps.push(fps);
        h.gpu.push(g.util);
        h.gpu_temp.push(g.temp);
        h.gpu_power.push(g.power_w);
        h.gpu_clock.push(g.clock_mhz);
        h.vram.push(g.vram_used_gb);
        h.cpu.push(self.sys.global_cpu_usage());
        h.cpu_temp.push(cpu_t);
        h.acpi_temp.push(acpi);
        h.ram.push(self.ram_used);
        h.latency.push(lat);
        h.net_down.push(self.net.0);
        h.net_up.push(self.net.1);
    }

    fn recent_frames<T>(&self, f: impl Fn(&sources::Frame) -> Option<T>) -> Vec<T> {
        let Some(g) = self.game.as_ref() else { return Vec::new() };
        let s = g.pm.state.lock().unwrap();
        let now = Instant::now();
        s.frames.iter().filter(|fr| now - fr.at < Duration::from_secs(1)).filter_map(f).collect()
    }

    fn fps_stats(&self) -> Option<(f32, f32, f32, f32)> {
        let g = self.game.as_ref()?;
        let s = g.pm.state.lock().unwrap();
        sources::frame_stats(&s.frames, Duration::from_millis(1000), Duration::from_secs(10))
    }

    fn latency(&self) -> Option<f32> {
        let v = self.recent_frames(|f| f.latency);
        (!v.is_empty()).then(|| v.iter().sum::<f32>() / v.len() as f32)
    }

    fn fg(&self) -> Option<sources::FgSplit> {
        let g = self.game.as_ref()?;
        let s = g.pm.state.lock().unwrap();
        sources::fg_split(&s.frames, Duration::from_secs(2))
    }

    fn gpu_busy(&self) -> Option<f32> {
        let v = self.recent_frames(|f| f.gpu_busy);
        (!v.is_empty()).then(|| v.iter().sum::<f32>() / v.len() as f32)
    }
}

/// The window and taskbar icon.
fn app_icon() -> egui::IconData {
    eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")).expect("bundled icon")
}

pub fn run(fixed_pid: Option<u32>, open_settings: Option<String>, surface: Surface) {
    let mon = win::target_monitor();
    let (pos, size) = match &mon {
        Some(m) => {
            let s = m.dpi as f32 / 96.0;
            ([m.rect.left as f32, m.rect.top as f32], [m.rect.w() as f32 / s, m.rect.h() as f32 / s])
        }
        None => ([100.0, 100.0], [1280.0, 800.0]),
    };
    let base = egui::ViewportBuilder::default().with_icon(app_icon()).with_title(TITLE).with_decorations(false).with_active(false).with_resizable(false);
    let viewport = match surface {
        // Transparent lets the overlay windows be see-through; the dashboard paints its own background.
        Surface::Dashboard => base.with_position(pos).with_inner_size(size).with_transparent(true),
        Surface::Overlay => base
            .with_position([-20000.0, -20000.0])
            .with_inner_size([64.0, 64.0])
            .with_taskbar(false)
            .with_mouse_passthrough(true)
            .with_transparent(true),
        Surface::Settings => egui::ViewportBuilder::default().with_icon(app_icon()).with_title(SETTINGS_TITLE).with_inner_size([820.0, 620.0]).with_min_inner_size([560.0, 420.0]),
    };
    let opts = eframe::NativeOptions {
        viewport,
        centered: surface == Surface::Settings,
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    let _ = eframe::run_native(
        TITLE,
        opts,
        Box::new(move |cc| {
            let mut v = egui::Visuals::dark();
            v.panel_fill = BG;
            v.window_fill = PANEL;
            v.extreme_bg_color = BG;
            v.window_stroke = Stroke::new(1.0, EDGE);
            cc.egui_ctx.set_visuals(v);
            let mut app = App::new(fixed_pid, surface, &cc.egui_ctx);
            if let Some(tab) = open_settings.as_deref().or((surface == Surface::Settings).then_some("overlay")) {
                app.studio.open_tab(tab);
            }
            Ok(Box::new(app))
        }),
    );
}

impl eframe::App for App {
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.studio_shutdown();
    }

    fn clear_color(&self, _: &egui::Visuals) -> [f32; 4] {
        [0.0; 4] // overlays are transparent; the dashboard fills its own background
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.place();
        if self.close_now {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        if self.last_sample.elapsed() >= Duration::from_millis(250) {
            let rtss = sources::read_rtss();
            self.studio_before_game_check();
            if self.surface != Surface::Settings {
                self.update_game(&ctx, rtss.as_deref());
            }
            self.sample(rtss.as_deref());
            self.bench_sample();
        }
        ctx.request_repaint_after(Duration::from_millis(if self.editing || self.studio.busy() { 16 } else { 250 }));

        if self.surface != Surface::Dashboard {
            if self.surface == Surface::Settings {
                ui.painter().rect_filled(ui.max_rect(), CornerRadius::ZERO, BG);
            }
            self.studio_tick(&ctx);
            if self.surface == Surface::Settings && !self.studio.open {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            return;
        }

        let mut preview_rect: Option<Rect> = None;
        egui::CentralPanel::default().frame(egui::Frame::NONE.fill(BG)).show(ui, |ui| {
            let full = ui.max_rect();
            let p = ui.painter().clone();
            let u = (full.height() / 100.0).min(full.width() / 160.0);
            let pad = u * 1.2;
            let inner = full.shrink(pad);

            let header = Rect::from_min_size(inner.min, vec2(inner.width(), u * 9.0));
            self.draw_header(ui, &p, header, u);

            let body = Rect::from_min_max(pos2(inner.left(), header.bottom() + pad), inner.max);
            let (placed, rows) = self.layout.pack();
            let cols = self.layout.columns.max(1) as f32;
            let rows_f = rows.max(1) as f32;
            let cw = (body.width() - pad * (cols - 1.0)) / cols;
            let rh = (body.height() - pad * (rows_f - 1.0)) / rows_f;
            let pointer = ctx.input(|i| i.pointer.hover_pos());
            let released = ctx.input(|i| i.pointer.any_released());
            let mut drop_on: Option<Pane> = None;

            for &(pane, c, r, w, h) in &placed {
                let rect = Rect::from_min_size(
                    pos2(body.left() + c as f32 * (cw + pad), body.top() + r as f32 * (rh + pad)),
                    vec2(cw * w as f32 + pad * (w as f32 - 1.0), rh * h as f32 + pad * (h as f32 - 1.0)),
                );
                if pane == Pane::Preview {
                    preview_rect = Some(rect);
                }
                self.draw_pane(&p, pane, rect, u);
                if self.editing {
                    let resp = ui.interact(rect, egui::Id::new(("pane", pane.id())), egui::Sense::drag());
                    if resp.drag_started() {
                        self.dragging = Some(pane);
                    }
                    let hovered = pointer.is_some_and(|pt| rect.contains(pt));
                    let is_src = self.dragging == Some(pane);
                    let col = if is_src {
                        C_FPS
                    } else if self.dragging.is_some() && hovered {
                        GOOD
                    } else {
                        DIM
                    };
                    p.rect_filled(rect, CornerRadius::same((u * 1.2) as u8), Color32::from_black_alpha(if is_src { 170 } else { 110 }));
                    p.rect_stroke(rect, CornerRadius::same((u * 1.2) as u8), Stroke::new(2.0, col), StrokeKind::Inside);
                    text(&p, rect.center() - vec2(0.0, u * 1.2), Align2::CENTER_CENTER, pane.label(), u * 2.4, TEXT);
                    text(&p, rect.center() + vec2(0.0, u * 1.6), Align2::CENTER_CENTER, "drag onto another pane to move", u * 1.5, DIM);
                    if released && hovered && self.dragging.is_some_and(|d| d != pane) {
                        drop_on = Some(pane);
                    }
                }
            }
            if let (Some(src), Some(dst)) = (self.dragging, drop_on) {
                self.layout.move_before(src, dst);
                self.layout.save();
            }
            if released {
                self.dragging = None;
            }
            if placed.is_empty() {
                text(&p, body.center(), Align2::CENTER_CENTER, "All panes are hidden. Use Layout to show some.", u * 2.2, DIM);
            }
        });

        // Preview thumbnail: only while its pane is shown and nothing is drawn over it.
        match preview_rect {
            Some(r) if !self.editing && !self.studio.busy() => self.update_thumb(&ctx, r),
            _ => self.thumb = None,
        }

        if self.editing {
            self.layout_window(&ctx);
        }
        self.studio_tick(&ctx);
    }
}

// ------------------------------------------------------------------ drawing helpers

fn heat(v: f32, warn: f32, hot: f32) -> Color32 {
    if v >= hot {
        Color32::from_rgb(248, 81, 73)
    } else if v >= warn {
        Color32::from_rgb(250, 176, 5)
    } else {
        GOOD
    }
}

fn panel(p: &egui::Painter, r: Rect, u: f32) {
    p.rect(r, CornerRadius::same((u * 1.2) as u8), PANEL, Stroke::new(1.0, EDGE), StrokeKind::Inside);
}

fn text(p: &egui::Painter, pos: Pos2, align: Align2, s: impl ToString, size: f32, c: Color32) -> Rect {
    p.text(pos, align, s.to_string(), FontId::proportional(size), c)
}

fn mono(p: &egui::Painter, pos: Pos2, align: Align2, s: impl ToString, size: f32, c: Color32) -> Rect {
    p.text(pos, align, s.to_string(), FontId::monospace(size), c)
}

/// Area graph with a faint grid.
fn graph(p: &egui::Painter, r: Rect, data: &VecDeque<f32>, top: f32, color: Color32, cap: usize, fill: bool) {
    if fill {
        for i in 1..4 {
            let y = r.top() + r.height() * i as f32 / 4.0;
            p.line_segment([pos2(r.left(), y), pos2(r.right(), y)], Stroke::new(1.0, Color32::from_rgb(24, 28, 34)));
        }
    }
    if data.len() < 2 || r.width() < 2.0 {
        return;
    }
    let top = top.max(1e-3);
    let n = cap.max(data.len());
    let step = r.width() / (n - 1) as f32;
    let x0 = r.right() - step * (data.len() - 1) as f32;
    let pts: Vec<Pos2> = data
        .iter()
        .enumerate()
        .map(|(i, v)| pos2(x0 + i as f32 * step, r.bottom() - (v / top).clamp(0.0, 1.0) * r.height()))
        .collect();
    if fill {
        let mut mesh = Mesh::default();
        let (ft, fb) = (color.gamma_multiply(0.35), color.gamma_multiply(0.02));
        for w in pts.windows(2) {
            let i = mesh.vertices.len() as u32;
            mesh.colored_vertex(w[0], ft);
            mesh.colored_vertex(w[1], ft);
            mesh.colored_vertex(pos2(w[1].x, r.bottom()), fb);
            mesh.colored_vertex(pos2(w[0].x, r.bottom()), fb);
            mesh.add_triangle(i, i + 1, i + 2);
            mesh.add_triangle(i, i + 2, i + 3);
        }
        p.add(Shape::mesh(mesh));
    }
    p.add(Shape::line(pts, Stroke::new(2.0, color)));
}

fn auto_top(series: &[&VecDeque<f32>]) -> f32 {
    series.iter().flat_map(|s| s.iter().copied()).fold(1e-3, f32::max) * 1.15
}

fn badge_width(p: &egui::Painter, s: &str, u: f32) -> f32 {
    p.layout_no_wrap(s.to_string(), FontId::proportional(u * 1.9), TEXT).size().x + u * 1.6
}

fn badge(p: &egui::Painter, at: Pos2, s: &str, c: Color32, u: f32) -> f32 {
    let galley = p.layout_no_wrap(s.to_string(), FontId::proportional(u * 1.9), c);
    let r = Rect::from_min_size(at, galley.size() + vec2(u * 1.6, u * 0.8));
    p.rect(r, CornerRadius::same((u * 0.6) as u8), c.gamma_multiply(0.12), Stroke::new(1.0, c.gamma_multiply(0.6)), StrokeKind::Inside);
    p.galley(r.min + vec2(u * 0.8, u * 0.4), galley, c);
    r.width()
}

#[derive(Clone, Copy)]
enum Icon {
    Gpu,
    Cpu,
    Thermo,
    Memory,
    Power,
    Clock,
    Latency,
    Network,
    Gauge,
    Pulse,
    Screen,
}

/// Small line icons drawn with the painter, so they never depend on font glyphs.
fn icon(p: &egui::Painter, kind: Icon, c: Pos2, s: f32, col: Color32) {
    let st = Stroke::new((s * 0.11).max(1.2), col);
    let h = s * 0.5;
    let r = Rect::from_center_size(c, Vec2::splat(s));
    match kind {
        Icon::Cpu => {
            let core = r.shrink(s * 0.22);
            p.rect_stroke(core, CornerRadius::same((s * 0.08) as u8), st, StrokeKind::Middle);
            p.rect_filled(core.shrink(s * 0.16), CornerRadius::ZERO, col);
            for i in 0..3 {
                let t = core.left() + core.width() * (0.2 + 0.3 * i as f32);
                let v = core.top() + core.height() * (0.2 + 0.3 * i as f32);
                p.line_segment([pos2(t, r.top()), pos2(t, core.top())], st);
                p.line_segment([pos2(t, core.bottom()), pos2(t, r.bottom())], st);
                p.line_segment([pos2(r.left(), v), pos2(core.left(), v)], st);
                p.line_segment([pos2(core.right(), v), pos2(r.right(), v)], st);
            }
        }
        Icon::Gpu => {
            let card = Rect::from_min_max(pos2(r.left(), c.y - h * 0.62), pos2(r.right(), c.y + h * 0.5));
            p.rect_stroke(card, CornerRadius::same((s * 0.08) as u8), st, StrokeKind::Middle);
            p.circle_stroke(pos2(card.left() + card.width() * 0.33, card.center().y), card.height() * 0.3, st);
            p.circle_stroke(pos2(card.left() + card.width() * 0.72, card.center().y), card.height() * 0.3, st);
            p.line_segment([pos2(card.left() + s * 0.12, card.bottom()), pos2(card.left() + s * 0.12, r.bottom())], st);
            p.line_segment([pos2(card.left() + s * 0.3, card.bottom() + s * 0.12), pos2(card.right() - s * 0.2, card.bottom() + s * 0.12)], st);
        }
        Icon::Thermo => {
            let bulb = pos2(c.x, r.bottom() - s * 0.2);
            p.line_segment([pos2(c.x, r.top() + s * 0.1), pos2(c.x, bulb.y)], Stroke::new(s * 0.24, col));
            p.circle_filled(bulb, s * 0.2, col);
            for i in 0..3 {
                let y = r.top() + s * (0.2 + 0.15 * i as f32);
                p.line_segment([pos2(c.x + s * 0.2, y), pos2(c.x + s * 0.34, y)], st);
            }
        }
        Icon::Memory => {
            let stick = Rect::from_min_max(pos2(r.left(), c.y - h * 0.55), pos2(r.right(), c.y + h * 0.3));
            p.rect_stroke(stick, CornerRadius::same((s * 0.05) as u8), st, StrokeKind::Middle);
            for i in 0..3 {
                let x = stick.left() + stick.width() * (0.22 + 0.28 * i as f32);
                p.rect_filled(Rect::from_center_size(pos2(x, stick.center().y), vec2(s * 0.14, stick.height() * 0.45)), CornerRadius::ZERO, col);
            }
            for i in 0..5 {
                let x = stick.left() + stick.width() * (0.12 + 0.19 * i as f32);
                p.line_segment([pos2(x, stick.bottom()), pos2(x, r.bottom() - s * 0.08)], st);
            }
        }
        Icon::Power => {
            let pts = vec![
                pos2(c.x + s * 0.12, r.top()),
                pos2(r.left() + s * 0.15, c.y + s * 0.08),
                pos2(c.x, c.y + s * 0.08),
                pos2(c.x - s * 0.12, r.bottom()),
                pos2(r.right() - s * 0.15, c.y - s * 0.08),
                pos2(c.x, c.y - s * 0.08),
            ];
            p.add(Shape::convex_polygon(pts[..3].to_vec(), col, Stroke::NONE));
            p.add(Shape::convex_polygon(pts[3..].to_vec(), col, Stroke::NONE));
            p.add(Shape::convex_polygon(vec![pts[2], pts[5], pts[0], pts[1]], col, Stroke::NONE));
            p.add(Shape::convex_polygon(vec![pts[5], pts[2], pts[3], pts[4]], col, Stroke::NONE));
        }
        Icon::Clock => {
            p.circle_stroke(c, h * 0.9, st);
            p.line_segment([c, c + vec2(0.0, -h * 0.6)], st);
            p.line_segment([c, c + vec2(h * 0.45, h * 0.2)], st);
        }
        Icon::Latency => {
            let cc = c + vec2(0.0, s * 0.06);
            p.circle_stroke(cc, h * 0.8, st);
            p.line_segment([pos2(c.x - s * 0.12, r.top()), pos2(c.x + s * 0.12, r.top())], st);
            p.line_segment([pos2(c.x, r.top()), pos2(c.x, cc.y - h * 0.8)], st);
            p.line_segment([cc, cc + vec2(h * 0.35, -h * 0.4)], st);
        }
        Icon::Network => {
            let (x1, x2) = (c.x - s * 0.2, c.x + s * 0.2);
            p.line_segment([pos2(x1, r.top() + s * 0.1), pos2(x1, r.bottom() - s * 0.05)], st);
            p.line_segment([pos2(x1, r.bottom() - s * 0.05), pos2(x1 - s * 0.16, r.bottom() - s * 0.25)], st);
            p.line_segment([pos2(x1, r.bottom() - s * 0.05), pos2(x1 + s * 0.16, r.bottom() - s * 0.25)], st);
            p.line_segment([pos2(x2, r.bottom() - s * 0.1), pos2(x2, r.top() + s * 0.05)], st);
            p.line_segment([pos2(x2, r.top() + s * 0.05), pos2(x2 - s * 0.16, r.top() + s * 0.25)], st);
            p.line_segment([pos2(x2, r.top() + s * 0.05), pos2(x2 + s * 0.16, r.top() + s * 0.25)], st);
        }
        Icon::Gauge => {
            let cc = c + vec2(0.0, s * 0.18);
            let pts: Vec<Pos2> = (0..=16)
                .map(|i| {
                    let a = std::f32::consts::PI * (1.0 + i as f32 / 16.0);
                    cc + vec2(a.cos(), a.sin()) * h * 0.95
                })
                .collect();
            p.add(Shape::line(pts, st));
            p.line_segment([cc, cc + vec2(h * 0.55, -h * 0.55)], st);
            p.circle_filled(cc, s * 0.08, col);
        }
        Icon::Pulse => {
            let pts = vec![
                pos2(r.left(), c.y),
                pos2(r.left() + s * 0.25, c.y),
                pos2(r.left() + s * 0.38, r.top() + s * 0.1),
                pos2(r.left() + s * 0.55, r.bottom() - s * 0.1),
                pos2(r.left() + s * 0.7, c.y),
                pos2(r.right(), c.y),
            ];
            p.add(Shape::line(pts, st));
        }
        Icon::Screen => {
            let scr = Rect::from_min_max(r.min + vec2(0.0, s * 0.08), pos2(r.right(), c.y + s * 0.22));
            p.rect_stroke(scr, CornerRadius::same((s * 0.06) as u8), st, StrokeKind::Middle);
            p.line_segment([pos2(c.x, scr.bottom()), pos2(c.x, r.bottom() - s * 0.08)], st);
            p.line_segment([pos2(c.x - s * 0.22, r.bottom() - s * 0.08), pos2(c.x + s * 0.22, r.bottom() - s * 0.08)], st);
        }
    }
}

/// Single-line text cut with an ellipsis at `max_w`.
fn text_fit(p: &egui::Painter, pos: Pos2, align: Align2, s: &str, size: f32, c: Color32, max_w: f32) -> Rect {
    let mut job = egui::text::LayoutJob::simple_singleline(s.to_string(), FontId::proportional(size), c);
    job.wrap = egui::text::TextWrapping { max_width: max_w.max(1.0), max_rows: 1, break_anywhere: true, overflow_character: Some('…') };
    let galley = p.layout_job(job);
    let rect = align.anchor_size(pos, galley.size());
    p.galley(rect.min, galley, c);
    rect
}

// Shared pane geometry, in layout units.
const PAD: f32 = 1.4; // inner padding
const HEAD: f32 = 3.4; // title row height
const SUB: f32 = 2.4; // subtitle row height

/// Draws the common frame: icon + title on the left, optional value + unit on the right of the
/// title row, an optional subtitle row. Returns the content rect below.
fn pane_frame(p: &egui::Painter, r: Rect, u: f32, ic: Icon, color: Color32, title: &str, value: Option<(&str, &str, Color32)>, sub: Option<&str>) -> Rect {
    pane_frame_logo(p, r, u, ic, None, color, title, value, sub)
}

/// `pane_frame` with a brand's logo in place of the icon, when there is one.
#[allow(clippy::too_many_arguments)]
fn pane_frame_logo(p: &egui::Painter, r: Rect, u: f32, ic: Icon, logo: Option<&Logo>, color: Color32, title: &str, value: Option<(&str, &str, Color32)>, sub: Option<&str>) -> Rect {
    panel(p, r, u);
    let ip = r.shrink(u * PAD);
    let mid = ip.top() + u * HEAD * 0.5;
    let indent = match logo {
        Some(l) => l.draw(p, pos2(ip.left(), mid), u) + u * 0.9,
        None => {
            icon(p, ic, pos2(ip.left() + u * 1.0, mid), u * 2.0, color);
            u * 2.6
        }
    };
    let mut title_right = ip.right();
    if let Some((v, unit, vc)) = value {
        let ur = text(p, pos2(ip.right(), mid + u * 0.3), Align2::RIGHT_CENTER, unit, u * 1.5, DIM);
        let vr = mono(p, pos2(ur.left() - u * 0.4, mid), Align2::RIGHT_CENTER, v, u * 3.2, vc);
        title_right = vr.left() - u;
    }
    text_fit(p, pos2(ip.left() + indent, mid), Align2::LEFT_CENTER, &title.to_uppercase(), u * 1.6, DIM, title_right - ip.left() - indent);
    let mut top = ip.top() + u * HEAD;
    if let Some(s) = sub {
        text_fit(p, pos2(ip.left(), top + u * SUB * 0.5), Align2::LEFT_CENTER, s, u * 1.5, FAINT_TEXT, ip.width());
        top += u * SUB;
    }
    Rect::from_min_max(pos2(ip.left(), top + u * 0.6), ip.max)
}

const FAINT_TEXT: Color32 = Color32::from_rgb(98, 106, 118);

struct Tile<'a> {
    icon: Icon,
    logo: Option<&'a Logo>,
    title: &'a str,
    value: String,
    unit: &'a str,
    sub: String,
    color: Color32,
    value_color: Option<Color32>,
    series: Vec<(&'a VecDeque<f32>, Color32)>,
    max: f32,
    cores: Option<&'a [f32]>,
}

fn tile(p: &egui::Painter, r: Rect, u: f32, t: Tile) {
    let mut gr = pane_frame_logo(p, r, u, t.icon, t.logo, t.color, t.title, Some((&t.value, t.unit, t.value_color.unwrap_or(TEXT))), Some(&t.sub));
    if let Some(cores) = t.cores.filter(|c| !c.is_empty()) {
        let strip = Rect::from_min_size(gr.min, vec2(gr.width(), u * 1.8));
        let bw = strip.width() / cores.len() as f32;
        for (i, c) in cores.iter().enumerate() {
            let h = (c / 100.0).clamp(0.04, 1.0) * strip.height();
            let b = Rect::from_min_max(pos2(strip.left() + i as f32 * bw + 1.0, strip.bottom() - h), pos2(strip.left() + (i + 1) as f32 * bw - 1.0, strip.bottom()));
            p.rect_filled(b, CornerRadius::ZERO, heat(*c, 70.0, 95.0).gamma_multiply(0.85));
        }
        gr.min.y = strip.bottom() + u * 0.6;
    }
    if gr.height() > u {
        let series: Vec<&VecDeque<f32>> = t.series.iter().map(|s| s.0).collect();
        let top = if t.max > 0.0 { t.max } else { auto_top(&series) };
        for (i, (s, c)) in t.series.iter().enumerate() {
            graph(p, gr, s, top, *c, HISTORY, i == 0);
        }
    }
}

// ------------------------------------------------------------------ panes

/// Content rect that `pane_frame` returns, for callers that need it without drawing.
fn content_rect(r: Rect, u: f32, has_sub: bool) -> Rect {
    let ip = r.shrink(u * PAD);
    let top = ip.top() + u * HEAD + if has_sub { u * SUB } else { 0.0 };
    Rect::from_min_max(pos2(ip.left(), top + u * 0.6), ip.max)
}

/// Small faint note at the right end of a pane's title row.
fn title_note(p: &egui::Painter, r: Rect, u: f32, s: &str) {
    let ip = r.shrink(u * PAD);
    text(p, pos2(ip.right(), ip.top() + u * HEAD * 0.5), Align2::RIGHT_CENTER, s, u * 1.4, FAINT_TEXT);
}

fn button(ui: &egui::Ui, p: &egui::Painter, r: Rect, id: &str, label: &str, active: bool, u: f32) -> bool {
    let resp = ui.interact(r, egui::Id::new(id), egui::Sense::click());
    let c = if active { C_FPS } else if resp.hovered() { TEXT } else { DIM };
    p.rect(r, CornerRadius::same((u * 0.6) as u8), c.gamma_multiply(0.10), Stroke::new(1.0, c.gamma_multiply(0.6)), StrokeKind::Inside);
    text(p, r.center(), Align2::CENTER_CENTER, label, u * 1.6, c);
    resp.clicked()
}

impl App {
    fn draw_header(&mut self, ui: &mut egui::Ui, p: &egui::Painter, r: Rect, u: f32) {
        panel(p, r, u);
        let ip = r.shrink(u * 1.2);
        let mid = ip.center().y;
        let bh = u * 3.2;

        // Right cluster, right to left, all centred on the same line.
        let close = Rect::from_center_size(pos2(ip.right() - bh * 0.5, mid), Vec2::splat(bh));
        let cresp = ui.interact(close, egui::Id::new("close"), egui::Sense::click());
        let cc = if cresp.hovered() { Color32::from_rgb(248, 81, 73) } else { DIM };
        p.rect(close, CornerRadius::same((u * 0.6) as u8), cc.gamma_multiply(0.10), Stroke::new(1.0, cc.gamma_multiply(0.6)), StrokeKind::Inside);
        let k = u * 0.7;
        p.line_segment([close.center() + vec2(-k, -k), close.center() + vec2(k, k)], Stroke::new(2.0, cc));
        p.line_segment([close.center() + vec2(-k, k), close.center() + vec2(k, -k)], Stroke::new(2.0, cc));
        if cresp.clicked() {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
        }
        let lay = Rect::from_min_max(pos2(close.left() - u - u * 9.0, mid - bh * 0.5), pos2(close.left() - u, mid + bh * 0.5));
        if button(ui, p, lay, "layout-btn", if self.editing { "Done" } else { "Layout" }, self.editing, u) {
            self.editing = !self.editing;
            self.dragging = None;
        }
        let set = lay.translate(vec2(-(lay.width() + u), 0.0));
        if button(ui, p, set, "settings-btn", "Settings", self.studio.open, u) {
            self.studio.open = !self.studio.open;
        }
        let rec = set.translate(vec2(-(set.width() + u), 0.0));
        let rec_label = match self.studio.recording() {
            Some(t) => format!("Stop {:02}:{:02}", t as u32 / 60, t as u32 % 60),
            None => "Record".into(),
        };
        if button(ui, p, rec, "rec-btn", &rec_label, self.studio.recording().is_some(), u) {
            self.rec_button();
        }
        let bench = rec.translate(vec2(-(rec.width() + u), 0.0));
        let bench_label = match self.studio.benchmarking() {
            Some(t) => format!("Stop {:.0}s", t),
            None => "Benchmark".into(),
        };
        if button(ui, p, bench, "bench-btn", &bench_label, self.studio.benchmarking().is_some(), u) {
            self.bench_toggle();
        }
        let clock = mono(p, pos2(bench.left() - u * 2.0, mid), Align2::RIGHT_CENTER, local_time(), u * 3.6, TEXT);

        let sx = clock.left() - u * 2.0;
        let pw = win::power();
        let ptxt = match (pw.on_ac, pw.battery) {
            (true, Some(b)) => format!("Plugged in · {b}%"),
            (false, Some(b)) => format!("On battery · {b}%"),
            (true, None) => "Plugged in".into(),
            (false, None) => "On battery".into(),
        };
        let pr = text(p, pos2(sx, mid - u * 1.3), Align2::RIGHT_CENTER, ptxt, u * 1.5, if pw.on_ac { DIM } else { Color32::from_rgb(250, 176, 5) });
        let pm_on = self.game.as_ref().is_some_and(|g| g.pm.state.lock().unwrap().running);
        let gpu_on = self.gpu.lock().unwrap().ok;
        let mut x = sx;
        let mut leftmost = pr.left();
        let lhm_on = self.lhm.lock().unwrap().running;
        for (name, on) in [("LHM", lhm_on), ("Afterburner", self.ab_on), ("RTSS", self.rtss_on), ("PresentMon", pm_on), ("NVML", gpu_on)] {
            let tr = text(p, pos2(x, mid + u * 1.3), Align2::RIGHT_CENTER, name, u * 1.4, if on { DIM } else { FAINT });
            p.circle_filled(pos2(tr.left() - u * 0.7, tr.center().y), u * 0.35, if on { GOOD } else { FAINT });
            x = tr.left() - u * 2.2;
            leftmost = leftmost.min(tr.left() - u * 1.2);
        }

        // Left: game icon, title, details and badges, clipped before the right cluster.
        let lp = p.with_clip_rect(Rect::from_min_max(ip.min, pos2(leftmost - u * 2.0, ip.bottom())));
        let ir = Rect::from_min_size(ip.min, Vec2::splat(ip.height()));
        let x0 = ir.right() + u * 1.5;
        match &self.game {
            Some(g) => {
                if let Some(tex) = &g.icon {
                    lp.image(tex.id(), ir, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                } else {
                    lp.rect_filled(ir, CornerRadius::same(u as u8), EDGE);
                    text(&lp, ir.center(), Align2::CENTER_CENTER, g.info.title.chars().next().unwrap_or('?'), u * 3.6, TEXT);
                }
                let tr = text(&lp, pos2(x0, mid - u * 1.6), Align2::LEFT_CENTER, &g.info.title, u * 3.0, TEXT);
                let up = self.session_start.elapsed().as_secs();
                text(
                    &lp,
                    pos2(tr.right() + u * 1.5, mid - u * 1.6),
                    Align2::LEFT_CENTER,
                    format!("{}  ·  pid {}  ·  {:02}:{:02}:{:02}", g.info.exe_name, g.info.pid, up / 3600, up / 60 % 60, up % 60),
                    u * 1.5,
                    FAINT_TEXT,
                );
                let feats = g.features.lock().unwrap().clone();
                let by = mid + u * 0.5;
                let mut bx = x0;
                let api = self
                    .rtss_api
                    .map(|s| s.to_string())
                    .or(feats.api.clone())
                    .unwrap_or_else(|| if feats.scanned { "API unknown".into() } else { "Scanning…".into() });
                // A static OpenGL import can be a fallback; DXGI presents mean it is really Direct3D.
                let api = if api == "OpenGL" && g.pm.state.lock().unwrap().runtime == "DXGI" { "Direct3D (DXGI)".to_string() } else { api };
                // Badges in priority order; whatever does not fit whole becomes a "+N" badge.
                let mut list: Vec<(String, Color32)> = vec![(api, C_FPS)];
                let (fg, fg_color) = frame_gen_label(g, &feats, self.lossless);
                list.push((fg, fg_color));
                list.extend(feats.upscalers.iter().map(|s| (s.to_string(), C_GPU)));
                if feats.reflex {
                    list.push(("Reflex".into(), C_LAT));
                }
                let mode = g.pm.state.lock().unwrap().present_mode.clone();
                if !mode.is_empty() {
                    list.push((mode, DIM));
                }
                let limit = leftmost - u * 2.0;
                let more_w = badge_width(&lp, "+9", u) + u * 0.8;
                for (i, (label, color)) in list.iter().enumerate() {
                    let w = badge_width(&lp, label, u);
                    let last = i + 1 == list.len();
                    if bx + w > limit - if last { 0.0 } else { more_w } {
                        badge(&lp, pos2(bx, by), &format!("+{}", list.len() - i), DIM, u);
                        break;
                    }
                    bx += badge(&lp, pos2(bx, by), label, *color, u) + u * 0.8;
                }
            }
            None => {
                self.logos.app.draw(&lp, pos2(ir.left(), mid), ir.width() / self.logos.app.width);
                text(&lp, pos2(x0, mid - u * 1.6), Align2::LEFT_CENTER, "Waiting for a game…", u * 3.0, TEXT);
                text(&lp, pos2(x0, mid + u * 1.6), Align2::LEFT_CENTER, "Start a game in fullscreen or borderless; it is picked up automatically.", u * 1.5, FAINT_TEXT);
            }
        }
    }

    fn draw_pane(&self, p: &egui::Painter, pane: Pane, r: Rect, u: f32) {
        let g = self.gpu.lock().unwrap().clone();
        let na = || "--".to_string();
        let h = &self.h;
        let base = |icon, title, value, unit, sub, color, series, max| Tile { icon, logo: None, title, value, unit, sub, color, value_color: None, series, max, cores: None };
        match pane {
            Pane::Fps => self.draw_fps(p, r, u),
            Pane::FrameTime => self.draw_frametime(p, r, u),
            Pane::Preview => self.draw_preview_frame(p, r, u),
            Pane::Temps => self.draw_temps(p, r, u, &g),
            Pane::GpuLoad => {
                let on = if g.in_use { "In use: " } else { "" };
                let more = if g.ok { format!(" · {:.0} MHz · {}", g.clock_mhz, g.pstate) } else { " · this game's load".into() };
                tile(p, r, u, Tile {
                    logo: self.logos.get(Brand::of(&g.name)),
                    ..base(
                        Icon::Gpu,
                        "GPU load",
                        if g.ok || g.in_use { format!("{:.0}", g.util) } else { na() },
                        "%",
                        if g.name.is_empty() { "No graphics card found".into() } else { format!("{on}{}{}", short_gpu(&g.name), if g.ok || g.in_use { more } else { String::new() }) },
                        C_GPU,
                        vec![(&h.gpu.0, C_GPU)],
                        100.0,
                    )
                })
            }
            Pane::GpuTemp => tile(p, r, u, Tile {
                value_color: g.ok.then(|| heat(g.temp, 75.0, 85.0)),
                ..base(
                    Icon::Thermo,
                    "GPU temperature",
                    if g.ok { format!("{:.0}", g.temp) } else { na() },
                    "°C",
                    if g.ok {
                        format!("Fan {} · limits: {}", g.fan_pct.map(|f| format!("{f:.0}%")).unwrap_or_else(|| "n/a".into()), if g.limits.is_empty() { "--" } else { &g.limits })
                    } else {
                        no_sensor(&g)
                    },
                    C_GPU,
                    vec![(&h.gpu_temp.0, C_GPU)],
                    100.0,
                )
            }),
            Pane::CpuLoad => tile(p, r, u, Tile {
                cores: Some(&self.cores),
                logo: self.logos.get(Brand::of(&self.cpu_name)),
                ..base(
                    Icon::Cpu,
                    "CPU load",
                    format!("{:.0}", h.cpu.0.back().copied().unwrap_or(0.0)),
                    "%",
                    format!("{} · {:.2} GHz · game {:.0}%", short_cpu(&self.cpu_name, self.cores.len()), self.cpu_freq as f32 / 1000.0, self.game_cpu),
                    C_CPU,
                    vec![(&h.cpu.0, C_CPU)],
                    100.0,
                )
            }),
            Pane::CpuTemp => {
                let t = self.cpu_temp();
                let sub = match t {
                    Some((_, "LibreHardwareMonitor")) => "CPU sensor via LibreHardwareMonitor".into(),
                    Some((_, "Afterburner")) => format!("CPU sensor via Afterburner{}", self.cpu_power.map(|w| format!(" · {w:.0} W")).unwrap_or_default()),
                    Some(_) if self.lhm.lock().unwrap().running => "Chassis zone (ACPI); run LibreHardwareMonitor as admin".into(),
                    Some(_) => "Chassis zone (ACPI); start LibreHardwareMonitor".into(),
                    None => "Start LibreHardwareMonitor for the CPU sensor".into(),
                };
                tile(p, r, u, Tile {
                    value_color: t.map(|t| heat(t.0, 80.0, 92.0)),
                    ..base(Icon::Thermo, "CPU temperature", t.map(|t| format!("{:.0}", t.0)).unwrap_or_else(na), "°C", sub, C_CPU, vec![(&h.cpu_temp.0, C_CPU)], 105.0)
                })
            }
            Pane::Vram => {
                let pct = g.vram_used_gb / g.vram_total_gb.max(0.1) * 100.0;
                tile(p, r, u, Tile {
                    value_color: (pct >= 85.0).then(|| heat(pct, 85.0, 95.0)),
                    ..base(
                        Icon::Memory,
                        "VRAM",
                        format!("{:.1}", g.vram_used_gb),
                        "GB",
                        if g.ok { format!("{:.0}% of {:.0} GB · memory {:.0} MHz", pct, g.vram_total_gb, g.mem_clock_mhz) } else { format!("Used by this game · {:.0} GB available", g.vram_total_gb) },
                        C_MEM,
                        vec![(&h.vram.0, C_MEM)],
                        g.vram_total_gb.max(1.0),
                    )
                })
            }
            Pane::Ram => {
                let pct = self.ram_used / self.ram_total.max(0.1) * 100.0;
                tile(p, r, u, Tile {
                    value_color: (pct >= 85.0).then(|| heat(pct, 85.0, 95.0)),
                    ..base(
                        Icon::Memory,
                        "System RAM",
                        format!("{:.1}", self.ram_used),
                        "GB",
                        format!("{:.0}% of {:.0} GB · game {:.1} GB", pct, self.ram_total, self.game_ram),
                        C_MEM,
                        vec![(&h.ram.0, C_MEM)],
                        self.ram_total.max(1.0),
                    )
                })
            }
            Pane::GpuPower => tile(p, r, u, base(
                Icon::Power,
                "GPU power",
                if g.ok { format!("{:.0}", g.power_w) } else { na() },
                "W",
                if g.ok { format!("{:.0}% of {:.0} W limit", g.power_w / g.power_limit_w.max(1.0) * 100.0, g.power_limit_w) } else { no_sensor(&g) },
                C_PWR,
                vec![(&h.gpu_power.0, C_PWR)],
                g.power_limit_w.max(10.0),
            )),
            Pane::Latency => tile(p, r, u, base(
                Icon::Latency,
                "Display latency",
                h.latency.0.back().filter(|v| **v > 0.0).map(|v| format!("{v:.1}")).unwrap_or_else(na),
                "ms",
                "Frame start to screen (PresentMon)".into(),
                C_LAT,
                vec![(&h.latency.0, C_LAT)],
                0.0,
            )),
            Pane::GpuClock => tile(p, r, u, base(
                Icon::Clock,
                "GPU clock",
                if g.ok { format!("{:.0}", g.clock_mhz) } else { na() },
                "MHz",
                if g.ok { format!("{} · memory controller {:.0}%", g.pstate, g.mem_ctrl) } else { no_sensor(&g) },
                C_GPU,
                vec![(&h.gpu_clock.0, C_GPU)],
                h.gpu_clock.max().max(500.0) * 1.1,
            )),
            Pane::Network => tile(p, r, u, base(
                Icon::Network,
                "Network",
                format!("{:.1}", self.net.0),
                "Mb/s",
                format!("Down {:.1} · up {:.1} Mb/s", self.net.0, self.net.1),
                C_NET,
                vec![(&h.net_down.0, C_NET), (&h.net_up.0, C_CPU)],
                0.0,
            )),
        }
    }

    fn draw_fps(&self, p: &egui::Painter, r: Rect, u: f32) {
        let stats = self.fps_stats();
        let fps = stats.map(|s| s.0).or(self.rtss_fps);
        let cr = pane_frame(p, r, u, Icon::Gauge, C_FPS, "Frames per second", None, None);
        let denied = self.game.as_ref().is_some_and(|g| g.pm.state.lock().unwrap().denied);
        let src = if stats.is_some() {
            "PresentMon"
        } else if self.rtss_fps.is_some() {
            "RTSS"
        } else if denied {
            "PresentMon: access denied"
        } else {
            "waiting for frames"
        };
        let mode = self.game.as_ref().zip(self.fg()).map(|(g, s)| fg_mode_name(&g.features.lock().unwrap(), &s));
        title_note(p, r, u, &mode.map(|m| format!("{m} · {src}")).unwrap_or_else(|| src.to_string()));

        let split = cr.left() + cr.width() * 0.46;
        let big = (cr.height() * 0.95).min((split - cr.left()) * 0.42);
        let fg = self.fg();
        match fps {
            Some(f) => {
                let fr = mono(p, pos2(cr.left() - u * 0.3, cr.center().y), Align2::LEFT_CENTER, format!("{f:.0}"), big, fps_color(f));
                let unit = if fg.is_some() { "fps shown" } else { "fps" };
                text(p, pos2(fr.right() + u * 0.6, fr.bottom() - big * 0.2), Align2::LEFT_BOTTOM, unit, u * 1.8, DIM);
            }
            None if denied => {
                let max_w = split - cr.left() - u;
                let y = cr.center().y;
                text_fit(p, pos2(cr.left(), y - u * 0.2), Align2::LEFT_BOTTOM, "FPS capture blocked", u * 2.0, TEXT, max_w);
                let ac = self.game.as_ref().and_then(|g| g.features.lock().unwrap().anticheat);
                let why = ac.map(|a| format!("Anti-cheat: {a}")).unwrap_or_else(|| "Windows refused access".into());
                text_fit(p, pos2(cr.left(), y + u * 0.2), Align2::LEFT_TOP, &why, u * 1.5, DIM, max_w);
                // RTSS counts frames its own way, and anti-cheat makers allow it in some games.
                let tip = if self.rtss_on { "RTSS is running but can't see this game" } else { "Try MSI Afterburner with RTSS 7.3.6+" };
                text_fit(p, pos2(cr.left(), y + u * 2.2), Align2::LEFT_TOP, tip, u * 1.5, DIM, max_w);
            }
            None => {
                text(p, pos2(cr.left(), cr.center().y), Align2::LEFT_CENTER, "No frames yet", u * 2.4, FAINT);
            }
        }
        let f1 = |v: Option<f32>, unit: &str| v.map(|v| format!("{v:.1} {unit}")).unwrap_or_else(|| "--".into());
        let ft = stats.map(|s| s.3).or(self.rtss_ft);
        let rows: Vec<(&str, String)> = match fg {
            Some(s) => vec![
                ("Rendered (base)", format!("{:.0} fps", s.base)),
                ("Generated", format!("{:.0} fps", s.generated)),
                (if s.tagged { "Multiplier" } else { "Multiplier (est.)" }, format!("×{:.1}", s.multiplier)),
                ("1% low", f1(stats.map(|s| s.1), "fps")),
                ("GPU busy / rendered", f1(s.base_gpu_ms, "ms")),
            ],
            None => vec![
                ("1% low", f1(stats.map(|s| s.1), "fps")),
                ("0.1% low", f1(stats.map(|s| s.2), "fps")),
                ("Frame time", f1(ft, "ms")),
                ("GPU busy", f1(self.gpu_busy(), "ms")),
            ],
        };
        let step = cr.height() / rows.len() as f32;
        for (i, (label, val)) in rows.iter().enumerate() {
            let y = cr.top() + step * (i as f32 + 0.5);
            if i > 0 {
                p.line_segment([pos2(split, cr.top() + step * i as f32), pos2(cr.right(), cr.top() + step * i as f32)], Stroke::new(1.0, EDGE));
            }
            text(p, pos2(split, y), Align2::LEFT_CENTER, label, u * 1.5, DIM);
            mono(p, pos2(cr.right(), y), Align2::RIGHT_CENTER, val, (step * 0.55).min(u * 2.4), if val == "--" { FAINT } else { TEXT });
        }
    }

    fn draw_frametime(&self, p: &egui::Painter, r: Rect, u: f32) {
        let gr = pane_frame(p, r, u, Icon::Pulse, C_FPS, "Frame time · every frame, last 6 s", None, None);
        let frames: VecDeque<f32> = match &self.game {
            Some(g) => {
                let s = g.pm.state.lock().unwrap();
                let now = Instant::now();
                s.frames.iter().filter(|f| now - f.at < Duration::from_secs(6)).map(|f| f.frametime).collect()
            }
            None => VecDeque::new(),
        };
        if frames.len() < 2 {
            text(p, gr.center(), Align2::CENTER_CENTER, "No frames yet (game minimized or paused)", u * 1.6, FAINT);
            return;
        }
        let mut sorted: Vec<f32> = frames.iter().copied().collect();
        sorted.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let median = sorted[sorted.len() / 2];
        let peak = *sorted.last().unwrap();
        // Scale to the 99th-percentile frame so one long hitch (a loading stall, say) does not
        // flatten everything else; bigger spikes clip at the top and the note still gives the max.
        let p99 = sorted[(sorted.len() * 99 / 100).min(sorted.len() - 1)];
        let top = (p99 * 1.5).max(median * 2.0).max(4.0).min(peak * 1.1);
        title_note(p, r, u, &format!("median {median:.1} ms · max {peak:.1} ms"));
        // More frames than pixels: one column per pixel, filled to the column's average with a
        // faint line at its worst frame, so spikes stay visible without hiding the typical frame.
        let cols = gr.width().max(2.0) as usize;
        if frames.len() > cols {
            let (mut avg, mut worst) = (VecDeque::with_capacity(cols), VecDeque::with_capacity(cols));
            for c in 0..cols {
                let a = c * frames.len() / cols;
                let b = ((c + 1) * frames.len() / cols).max(a + 1).min(frames.len());
                let chunk = frames.range(a..b);
                let n = (b - a) as f32;
                avg.push_back(chunk.clone().sum::<f32>() / n);
                worst.push_back(chunk.fold(0.0f32, |m, v| m.max(*v)));
            }
            graph(p, gr, &worst, top, C_FPS.gamma_multiply(0.35), cols, false);
            graph(p, gr, &avg, top, C_FPS, cols, true);
        } else {
            graph(p, gr, &frames, top, C_FPS, frames.len(), true);
        }
        let mut last_label = f32::INFINITY;
        for (ms, label) in [(33.333f32, "30 fps"), (16.667, "60 fps"), (8.333, "120 fps"), (6.944, "144 fps")] {
            if ms < top {
                let yy = gr.bottom() - ms / top * gr.height();
                p.line_segment([pos2(gr.left(), yy), pos2(gr.right(), yy)], Stroke::new(1.0, FAINT));
                // Lines can sit close together (120 and 144 fps); label only where there is room.
                if (yy - last_label).abs() >= u * 1.6 {
                    text(p, pos2(gr.left() + u * 0.3, yy - u * 0.2), Align2::LEFT_BOTTOM, label, u * 1.3, FAINT_TEXT);
                    last_label = yy;
                }
            }
        }
    }

    fn draw_temps(&self, p: &egui::Painter, r: Rect, u: f32, g: &GpuSample) {
        let cr = pane_frame(p, r, u, Icon::Thermo, C_CPU, "Temperatures", None, None);
        title_note(p, r, u, "0 to 105 °C · last 60 s");

        let mut rows: Vec<(String, Option<f32>, Color32, f32, f32)> = Vec::new();
        rows.push((format!("GPU · {}", short_gpu(&g.name)), g.ok.then_some(g.temp), C_GPU, 75.0, 85.0));
        rows.push(("CPU".into(), self.cpu_sensor(), C_CPU, 80.0, 92.0));
        for (name, t) in self.thermal.lock().unwrap().iter() {
            rows.push((format!("Chassis · ACPI {name}"), Some(*t), C_ACPI, 80.0, 92.0));
        }
        let lhm = self.lhm.lock().unwrap().clone();
        for (name, t) in &lhm.all {
            rows.push((name.clone(), Some(*t), C_MEM, 80.0, 95.0));
        }
        for (name, t) in self.ab_temps.iter().filter(|_| !lhm.running) {
            let n = name.to_lowercase();
            if n.contains("cpu") && !n.contains("gpu") {
                continue; // shown as the CPU row
            }
            rows.push((format!("{} · Afterburner", name.replace(" temperature", "")), Some(*t), C_PWR, 80.0, 95.0));
        }

        let list_w = (cr.width() * 0.42).max(u * 24.0).min(cr.width());
        // Only as many rows as fit legibly; the first rows (GPU, CPU, chassis) matter most.
        rows.truncate(((cr.height() / (u * 2.1)).floor() as usize).max(1));
        let step = (cr.height() / rows.len().max(1) as f32).min(u * 3.2);
        for (i, (name, t, c, warn, hot)) in rows.iter().enumerate() {
            let y = cr.top() + step * (i as f32 + 0.5);
            let (val, col) = match t {
                Some(t) => (format!("{t:.0}°C"), heat(*t, *warn, *hot)),
                None => ("--".into(), FAINT),
            };
            let vr = mono(p, pos2(cr.left() + list_w - u, y), Align2::RIGHT_CENTER, val, (step * 0.6).min(u * 2.2), col);
            p.circle_filled(pos2(cr.left() + u * 0.4, y), u * 0.35, *c);
            text_fit(p, pos2(cr.left() + u * 1.4, y), Align2::LEFT_CENTER, name, u * 1.5, DIM, vr.left() - cr.left() - u * 2.4);
        }

        let gr = Rect::from_min_max(pos2(cr.left() + list_w + u, cr.top()), cr.max);
        if gr.width() > u * 4.0 {
            let mut series = vec![(&self.h.gpu_temp.0, C_GPU)];
            if self.cpu_sensor().is_some() {
                series.push((&self.h.cpu_temp.0, C_CPU));
            }
            series.push((&self.h.acpi_temp.0, C_ACPI));
            for (i, (s, c)) in series.iter().enumerate() {
                graph(p, gr, s, 105.0, *c, HISTORY, i == 0);
            }
        }
    }

    fn draw_preview_frame(&self, p: &egui::Painter, r: Rect, u: f32) {
        let cr = pane_frame(p, r, u, Icon::Screen, DIM, "Game preview", None, None);
        p.rect_filled(cr, CornerRadius::same((u * 0.6) as u8), Color32::BLACK);
        let msg = match &self.game {
            None => "No game running",
            Some(g) => match g.hwnd {
                None => "Game window not found",
                Some(h) if win::is_minimized(h as _) => "Game is minimized",
                Some(_) => "Preview unavailable in exclusive fullscreen",
            },
        };
        text(p, cr.center(), Align2::CENTER_CENTER, msg, u * 1.6, FAINT);
    }

    fn update_thumb(&mut self, ctx: &egui::Context, r: Rect) {
        let src = self.game.as_ref().and_then(|g| g.hwnd).filter(|h| !win::is_minimized(*h as _));
        let Some(src) = src else {
            self.thumb = None;
            return;
        };
        if self.my_hwnd == 0 {
            return;
        }
        if self.thumb.as_ref().is_none_or(|t| t.source != src) {
            self.thumb = win::Thumbnail::new(self.my_hwnd as _, src as _);
        }
        if let Some(t) = &mut self.thumb {
            let ppp = ctx.pixels_per_point();
            let u = (ctx.content_rect().height() / 100.0).min(ctx.content_rect().width() / 160.0);
            let inner = content_rect(r, u, false);
            t.update(win::Rect {
                left: (inner.left() * ppp) as i32,
                top: (inner.top() * ppp) as i32,
                right: (inner.right() * ppp) as i32,
                bottom: (inner.bottom() * ppp) as i32,
            });
        }
    }

    fn layout_window(&mut self, ctx: &egui::Context) {
        let mut changed = false;
        let mut open = true;
        egui::Window::new("Customize panes")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
            .show(ctx, |ui| {
                ui.label("Tick to show a pane. W and H set its size in grid cells. Drag panes on the dashboard to reorder.");
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.label("Columns");
                    for n in 2..=6 {
                        if ui.selectable_label(self.layout.columns == n, n.to_string()).clicked() {
                            self.layout.columns = n;
                            changed = true;
                        }
                    }
                });
                ui.separator();
                let n = self.layout.items.len();
                let mut swap: Option<(usize, usize)> = None;
                egui::Grid::new("panes").num_columns(5).spacing([14.0, 6.0]).show(ui, |ui| {
                    for i in 0..n {
                        let it = &mut self.layout.items[i];
                        changed |= ui.checkbox(&mut it.visible, it.pane.label()).changed();
                        ui.horizontal(|ui| {
                            ui.label("W");
                            for w in 1..=4 {
                                if ui.selectable_label(it.w == w, w.to_string()).clicked() {
                                    it.w = w;
                                    changed = true;
                                }
                            }
                        });
                        ui.horizontal(|ui| {
                            ui.label("H");
                            for h in 1..=3 {
                                if ui.selectable_label(it.h == h, h.to_string()).clicked() {
                                    it.h = h;
                                    changed = true;
                                }
                            }
                        });
                        if ui.add_enabled(i > 0, egui::Button::new("Up")).clicked() {
                            swap = Some((i, i - 1));
                        }
                        if ui.add_enabled(i + 1 < n, egui::Button::new("Down")).clicked() {
                            swap = Some((i, i + 1));
                        }
                        ui.end_row();
                    }
                });
                if let Some((a, b)) = swap {
                    self.layout.items.swap(a, b);
                    changed = true;
                }
                ui.separator();
                ui.horizontal(|ui| {
                    if ui.button("Reset to default").clicked() {
                        self.layout = Layout::default();
                        changed = true;
                    }
                    if ui.button("Done").clicked() {
                        self.editing = false;
                    }
                });
            });
        if !open {
            self.editing = false;
        }
        if changed {
            self.layout.save();
        }
    }
}

fn fps_color(f: f32) -> Color32 {
    if f >= 55.0 {
        C_FPS
    } else if f >= 30.0 {
        Color32::from_rgb(250, 176, 5)
    } else {
        Color32::from_rgb(248, 81, 73)
    }
}

fn frame_gen_label(g: &Game, f: &Features, lossless: bool) -> (String, Color32) {
    let st = g.pm.state.lock().unwrap();
    let generated: Vec<&str> = st.frame_types.iter().filter(|t| !t.eq_ignore_ascii_case("Application")).map(|s| s.as_str()).collect();
    if !generated.is_empty() {
        return (format!("Frame Gen ON · {}", generated.join(", ")), C_PWR);
    }
    if let Some(s) = sources::fg_split(&st.frames, Duration::from_secs(2)) {
        return (fg_mode_name(f, &s), C_PWR);
    }
    if lossless {
        return ("Lossless Scaling running".into(), C_PWR);
    }
    if !f.frame_gen.is_empty() {
        return (format!("{} available", f.frame_gen.join(" + ")), C_PWR);
    }
    if f.scanned { ("No Frame Gen".into(), DIM) } else { ("Frame Gen: scanning".into(), DIM) }
}

/// "×4" when the multiplier sits on a whole mode (as MFG modes do), else one decimal.
fn fg_times(m: f32) -> String {
    if (m - m.round()).abs() < 0.15 { format!("×{}", m.round() as u32) } else { format!("×{m:.1}") }
}

/// Name the active frame generation. Untagged generated frames in a game that ships DLSS frame
/// generation are DLSS: above ×2 that is Multi Frame Generation (FSR FG stays at ×2, and XeSS
/// FG frames are tagged by PresentMon).
fn fg_mode_name(f: &Features, s: &sources::FgSplit) -> String {
    let x = fg_times(s.multiplier);
    if !s.tagged && f.frame_gen.contains(&"DLSS FG") {
        if s.multiplier > 2.5 {
            let unlocked = if f.mfg_unlock { " · unlocked" } else { "" };
            return format!("DLSS MFG {x}{unlocked}");
        }
        return format!("DLSS FG {x}");
    }
    format!("Frame Gen ON · {x}{}", if s.tagged { "" } else { " (est.)" })
}

/// `NVIDIA GeForce RTX 4060 Laptop GPU` -> `RTX 4060 Laptop`, `AMD Radeon(TM) 890M Graphics` -> `Radeon 890M`
fn short_gpu(name: &str) -> String {
    ["NVIDIA ", "GeForce ", "AMD ", "Intel(R) ", "(TM)", "(R)"]
        .iter()
        .fold(name.to_string(), |n, w| n.replace(w, ""))
        .replace(" Laptop GPU", " Laptop")
        .trim_end_matches(" Graphics")
        .to_string()
}

/// `AMD Ryzen AI 9 HX 370 w/ Radeon 890M` -> `Ryzen AI 9 HX 370`; the thread count if unnamed.
fn short_cpu(name: &str, threads: usize) -> String {
    let n = ["AMD ", "Intel(R) ", "(TM)", "(R)", " CPU", " Processor"].iter().fold(name.to_string(), |n, w| n.replace(w, ""));
    let n = n.split('@').next().unwrap_or("").split(" w/").next().unwrap_or("").split(" with ").next().unwrap_or("");
    let n = n.split_once(" Gen ").map(|(_, n)| n).unwrap_or(n).trim();
    if n.is_empty() { format!("{threads} threads") } else { n.to_string() }
}

fn no_sensor(g: &GpuSample) -> String {
    match g.name.is_empty() {
        true => "No graphics card found".into(),
        false => format!("No sensor for the {} yet", short_gpu(&g.name)),
    }
}

/// A brand's mark in its own colours, for a dark background.
struct Logo {
    tex: egui::TextureHandle,
    /// Width in layout units, chosen so the three look equally heavy.
    width: f32,
}

impl Logo {
    /// Draws it with its left edge at `at`, vertically centred; returns the width.
    fn draw(&self, p: &egui::Painter, at: Pos2, u: f32) -> f32 {
        let (w, s) = (self.width * u, self.tex.size_vec2());
        let r = Rect::from_center_size(pos2(at.x + w * 0.5, at.y), vec2(w, w * s.y / s.x));
        p.image(self.tex.id(), r, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), Color32::WHITE);
        w
    }
}

struct Logos {
    brands: [Logo; 3],
    /// This app's own.
    app: Logo,
}

impl Logos {
    fn new(ctx: &egui::Context) -> Logos {
        let load = |name: &str, png: &[u8], width| {
            let i = eframe::icon_data::from_png_bytes(png).expect("bundled logo");
            let img = egui::ColorImage::from_rgba_unmultiplied([i.width as usize, i.height as usize], &i.rgba);
            // Drawn far smaller than the file, so it needs mipmaps to stay smooth.
            let opts = egui::TextureOptions { mipmap_mode: Some(egui::TextureFilter::Linear), ..egui::TextureOptions::LINEAR };
            Logo { tex: ctx.load_texture(name, img, opts), width }
        };
        let brands = [
            load("logo-nvidia", include_bytes!("../assets/logos/nvidia.png"), 8.6),
            load("logo-amd", include_bytes!("../assets/logos/amd.png"), 4.8),
            load("logo-intel", include_bytes!("../assets/logos/intel.png"), 3.9),
        ];
        Logos { brands, app: load("logo-app", include_bytes!("../assets/icon.png"), 5.0) }
    }

    fn get(&self, b: Brand) -> Option<&Logo> {
        match b {
            Brand::Nvidia => Some(&self.brands[0]),
            Brand::Amd => Some(&self.brands[1]),
            Brand::Intel => Some(&self.brands[2]),
            Brand::Other => None,
        }
    }
}

fn local_time() -> String {
    unsafe {
        let mut t: windows_sys::Win32::Foundation::SYSTEMTIME = std::mem::zeroed();
        windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut t);
        format!("{:02}:{:02}", t.wHour, t.wMinute)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn split(m: f32, tagged: bool) -> sources::FgSplit {
        sources::FgSplit { base: 54.0, generated: 54.0 * (m - 1.0), multiplier: m, tagged, base_gpu_ms: None }
    }

    #[test]
    fn short_hardware_names() {
        assert_eq!(short_gpu("NVIDIA GeForce RTX 4060 Laptop GPU"), "RTX 4060 Laptop");
        assert_eq!(short_gpu("AMD Radeon(TM) 890M Graphics"), "Radeon 890M");
        assert_eq!(short_gpu("Intel(R) Arc(TM) A770 Graphics"), "Arc A770");
        assert_eq!(short_cpu("AMD Ryzen AI 9 HX 370 w/ Radeon 890M", 24), "Ryzen AI 9 HX 370");
        assert_eq!(short_cpu("13th Gen Intel(R) Core(TM) i7-13700K", 24), "Core i7-13700K");
        assert_eq!(short_cpu("Intel(R) Core(TM) i7-9750H CPU @ 2.60GHz", 12), "Core i7-9750H");
        assert_eq!(short_cpu("", 8), "8 threads");
    }

    #[test]
    fn names_dlss_modes() {
        let mut f = Features { frame_gen: vec!["DLSS FG", "FSR FG"], ..Default::default() };
        assert_eq!(fg_mode_name(&f, &split(2.02, false)), "DLSS FG ×2");
        assert_eq!(fg_mode_name(&f, &split(3.97, false)), "DLSS MFG ×4");
        f.mfg_unlock = true;
        assert_eq!(fg_mode_name(&f, &split(4.0, false)), "DLSS MFG ×4 · unlocked");
        assert_eq!(fg_mode_name(&f, &split(3.4, false)), "DLSS MFG ×3.4 · unlocked");
    }

    #[test]
    fn other_frame_gen_stays_generic() {
        let f = Features { frame_gen: vec!["FSR FG"], ..Default::default() };
        assert_eq!(fg_mode_name(&f, &split(2.0, false)), "Frame Gen ON · ×2 (est.)");
        let d = Features { frame_gen: vec!["DLSS FG"], ..Default::default() };
        assert_eq!(fg_mode_name(&d, &split(2.0, true)), "Frame Gen ON · ×2");
    }
}
