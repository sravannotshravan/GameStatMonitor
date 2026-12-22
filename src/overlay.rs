//! The in-game overlays: small, separate, click-through windows drawn on top of the game.
//! Nothing is injected into or hooked inside the game.
//!
//! Each overlay is an egui deferred viewport. It repaints on its own schedule (stats 4 times a
//! second, the controller only when input changes) without redrawing the dashboard.

use eframe::egui::{self, pos2, vec2, Align2, Color32, CornerRadius, FontId, Pos2, Rect, Shape, Stroke, StrokeKind, Vec2};

use crate::controller::{self, Pad};
use crate::settings::{OvItem, OverlayStyle, PadStyle, Settings};

pub const STATS_TITLE: &str = "GSM Stats Overlay";
pub const PAD_TITLE: &str = "GSM Controller Overlay";
/// The controller overlay's size at scale 1, in points.
pub const PAD_SIZE: Vec2 = vec2(240.0, 150.0);

/// What the stats overlay shows; refreshed by the dashboard 4 times a second.
#[derive(Clone, Default)]
pub struct Stats {
    pub fps: Option<f32>,
    pub low1: Option<f32>,
    pub low01: Option<f32>,
    pub frametime: Option<f32>,
    /// Recent frame times (ms), oldest first, already reduced to a few points per pixel.
    pub graph: Vec<f32>,
    /// (mode name, rendered fps), when frame generation is running.
    pub fg: Option<(String, f32)>,
    pub gpu_ok: bool,
    /// Short name of the GPU the game runs on; empty until it is known.
    pub gpu_name: String,
    pub gpu_load: f32,
    pub gpu_temp: f32,
    pub gpu_power: f32,
    pub gpu_clock: f32,
    pub vram: f32,
    pub cpu_load: f32,
    pub cpu_temp: Option<f32>,
    pub ram: f32,
    pub ram_total: f32,
    pub vram_total: f32,
    pub latency: Option<f32>,
    pub clock: String,
    /// Seconds into a running benchmark.
    pub rec: Option<f32>,
    /// A finished benchmark's one-line result, shown for a few seconds.
    pub toast: Option<String>,
    /// Settings are open: show the overlays even without a game, with sample numbers.
    pub preview: bool,
}

pub struct Shared {
    pub settings: Settings,
    pub stats: Stats,
    pub pad_preview: bool,
}

/// A colour theme for both overlays.
pub struct Theme {
    pub id: &'static str,
    pub name: &'static str,
    pub accent: Color32,
    pub label: Color32,
    pub text: Color32,
    /// Label colours for GPU, CPU, memory, power and latency; `None` uses `label` for all.
    pub cats: Option<[Color32; 5]>,
    pub good: Color32,
    pub warn: Color32,
    pub bad: Color32,
    /// Background tint (drawn with the background opacity).
    pub bg: Color32,
    /// Monospace labels, for the terminal look.
    pub mono_labels: bool,
}

const fn rgb(r: u8, g: u8, b: u8) -> Color32 {
    Color32::from_rgb(r, g, b)
}

pub static THEMES: [Theme; 6] = [
    Theme {
        id: "midnight",
        name: "Midnight",
        accent: rgb(56, 189, 248),
        label: rgb(150, 160, 175),
        text: rgb(235, 238, 243),
        cats: Some([rgb(132, 204, 22), rgb(251, 146, 60), rgb(167, 139, 250), rgb(244, 114, 182), rgb(250, 204, 21)]),
        good: rgb(74, 222, 128),
        warn: rgb(250, 204, 21),
        bad: rgb(248, 113, 113),
        bg: rgb(0, 0, 0),
        mono_labels: false,
    },
    Theme {
        id: "neon",
        name: "Neon",
        accent: rgb(255, 46, 196),
        label: rgb(0, 255, 213),
        text: rgb(255, 255, 255),
        cats: None,
        good: rgb(57, 255, 20),
        warn: rgb(255, 230, 0),
        bad: rgb(255, 49, 49),
        bg: rgb(20, 0, 40),
        mono_labels: false,
    },
    Theme {
        id: "ember",
        name: "Ember",
        accent: rgb(255, 122, 26),
        label: rgb(255, 186, 120),
        text: rgb(255, 244, 232),
        cats: None,
        good: rgb(255, 214, 102),
        warn: rgb(255, 140, 50),
        bad: rgb(255, 64, 64),
        bg: rgb(30, 8, 0),
        mono_labels: false,
    },
    Theme {
        id: "ice",
        name: "Ice",
        accent: rgb(147, 210, 255),
        label: rgb(170, 200, 225),
        text: rgb(245, 250, 255),
        cats: None,
        good: rgb(160, 240, 255),
        warn: rgb(255, 220, 140),
        bad: rgb(255, 130, 150),
        bg: rgb(4, 18, 34),
        mono_labels: false,
    },
    Theme {
        id: "mono",
        name: "Minimal",
        accent: rgb(255, 255, 255),
        label: rgb(170, 170, 170),
        text: rgb(255, 255, 255),
        cats: None,
        good: rgb(255, 255, 255),
        warn: rgb(255, 255, 255),
        bad: rgb(255, 120, 120),
        bg: rgb(0, 0, 0),
        mono_labels: false,
    },
    Theme {
        id: "terminal",
        name: "Terminal",
        accent: rgb(255, 176, 0),
        label: rgb(204, 140, 0),
        text: rgb(255, 204, 102),
        cats: None,
        good: rgb(255, 204, 102),
        warn: rgb(255, 150, 0),
        bad: rgb(255, 80, 40),
        bg: rgb(16, 10, 0),
        mono_labels: true,
    },
];

pub fn theme(id: &str) -> &'static Theme {
    THEMES.iter().find(|t| t.id == id).unwrap_or(&THEMES[0])
}

/// The theme with the user's accent colour applied.
struct Palette {
    t: &'static Theme,
    accent: Color32,
}

impl Palette {
    fn new(s: &Settings) -> Self {
        let t = theme(&s.ov_theme);
        Palette { t, accent: s.ov_accent.map(|c| rgb(c[0], c[1], c[2])).unwrap_or(t.accent) }
    }
    /// 0 GPU, 1 CPU, 2 memory, 3 power, 4 latency.
    fn cat(&self, i: usize) -> Color32 {
        self.t.cats.map(|c| c[i]).unwrap_or(self.t.label)
    }
    fn fps(&self, f: f32) -> Color32 {
        if f >= 58.0 {
            self.t.good
        } else if f >= 40.0 {
            self.t.warn
        } else {
            self.t.bad
        }
    }
    fn heat(&self, t: f32, warn: f32, hot: f32) -> Color32 {
        if t >= hot {
            self.t.bad
        } else if t >= warn {
            self.t.warn
        } else {
            self.t.text
        }
    }
}

const C_REC: Color32 = rgb(248, 81, 73);

struct Entry {
    label: String,
    label_color: Color32,
    value: String,
    color: Color32,
    /// Widest value expected, so the layout doesn't jitter as numbers change.
    template: &'static str,
    /// Fill for the optional load bar, 0..1.
    frac: Option<f32>,
}

fn entries(s: &Settings, st: &Stats) -> Vec<Entry> {
    let pal = Palette::new(s);
    let t = pal.t;
    let sample = st.preview && st.fps.is_none();
    let e = |label: &str, label_color: Color32, value: String, color: Color32, template: &'static str| Entry {
        label: label.into(),
        label_color,
        value,
        color,
        template,
        frac: None,
    };
    let n = |v: Option<f32>, d: usize| v.map(|v| format!("{v:.d$}")).unwrap_or_else(|| "--".into());
    let pct = |v: f32, total: f32| (total > 0.0).then(|| (v / total).clamp(0.0, 1.0));
    let mut out = Vec::new();
    if let Some(t) = st.rec {
        let t = t as u32;
        out.push(e("REC", C_REC, format!("{:02}:{:02}", t / 60, t % 60), C_REC, "00:00"));
    }
    // Sample numbers while the settings are open without a game.
    let (gl, gt, cl, ct, vr, vt, rm, rt) = if sample {
        (64.0, 71.0, 38.0, Some(78.0), 5.2, 8.0, 14.3, 32.0)
    } else {
        (st.gpu_load, st.gpu_temp, st.cpu_load, st.cpu_temp, st.vram, st.vram_total, st.ram, st.ram_total)
    };
    for item in &s.ov_items {
        match item {
            OvItem::Fps => {
                let f = if sample { Some(144.0) } else { st.fps };
                out.push(e("FPS", pal.accent, n(f, 0), f.map(|f| pal.fps(f)).unwrap_or(t.label), "0000"));
            }
            OvItem::Lows => {
                let (a, b) = if sample { (Some(98.0), Some(71.0)) } else { (st.low1, st.low01) };
                out.push(e("1%", t.label, n(a, 0), a.map(|f| pal.fps(f)).unwrap_or(t.label), "0000"));
                out.push(e("0.1%", t.label, n(b, 0), b.map(|f| pal.fps(f)).unwrap_or(t.label), "0000"));
            }
            OvItem::FrameTime => {
                let f = if sample { Some(6.9) } else { st.frametime };
                out.push(e("FT", t.label, format!("{} ms", n(f, 1)), t.text, "00.0 ms"));
            }
            OvItem::FrameGen => {
                let fg = if sample { Some(("DLSS MFG ×4".to_string(), 36.0)) } else { st.fg.clone() };
                if let Some((name, base)) = fg {
                    out.push(e(&name, pal.cat(3), format!("{base:.0} base"), t.text, "000 base"));
                }
            }
            OvItem::Graph => {}
            OvItem::Gpu => {
                let v = if st.gpu_ok || sample { format!("{gl:.0}% {gt:.0}°C") } else if gl > 0.0 { format!("{gl:.0}%") } else { "--".into() };
                out.push(Entry { frac: Some(gl / 100.0), ..e("GPU", pal.cat(0), v, pal.heat(gt, 80.0, 87.0), "100% 100°C") });
            }
            OvItem::GpuName => {
                let v = if sample { "RTX 4060" } else if st.gpu_name.is_empty() { "--" } else { &st.gpu_name };
                out.push(e("", t.label, v.to_string(), pal.cat(0), "RTX 4060"));
            }
            OvItem::GpuPower => out.push(e("PWR", pal.cat(3), format!("{:.0} W", st.gpu_power), t.text, "000 W")),
            OvItem::GpuClock => out.push(e("CLK", pal.cat(0), format!("{:.0} MHz", st.gpu_clock), t.text, "0000 MHz")),
            OvItem::Vram => out.push(Entry { frac: pct(vr, vt), ..e("VRAM", pal.cat(2), format!("{vr:.1} GB"), t.text, "00.0 GB") }),
            OvItem::Cpu => {
                let v = match ct {
                    Some(c) => format!("{cl:.0}% {c:.0}°C"),
                    None => format!("{cl:.0}%"),
                };
                out.push(Entry { frac: Some(cl / 100.0), ..e("CPU", pal.cat(1), v, pal.heat(ct.unwrap_or(0.0), 85.0, 95.0), "100% 100°C") });
            }
            OvItem::Ram => out.push(Entry { frac: pct(rm, rt), ..e("RAM", pal.cat(2), format!("{rm:.1} GB"), t.text, "00.0 GB") }),
            OvItem::Latency => out.push(e("LAT", pal.cat(4), format!("{} ms", n(st.latency, 1)), t.text, "000.0 ms")),
            OvItem::Clock => out.push(e("", t.label, st.clock.clone(), t.text, "00:00")),
        }
    }
    out
}

/// Text with a soft shadow so it stays readable on bright scenes without a background.
fn shadow_text(p: &egui::Painter, at: Pos2, align: Align2, s: &str, font: FontId, c: Color32, shadow: bool) -> Rect {
    if shadow {
        let a = (c.a() as f32 * 0.85) as u8;
        for d in [vec2(1.0, 1.0), vec2(-1.0, 1.0), vec2(1.0, -1.0), vec2(-1.0, -1.0)] {
            p.text(at + d, align, s, font.clone(), Color32::from_black_alpha(a));
        }
    }
    p.text(at, align, s, font, c)
}

fn width(p: &egui::Painter, s: &str, font: &FontId) -> f32 {
    p.layout_no_wrap(s.to_string(), font.clone(), Color32::WHITE).size().x
}

fn bar(p: &egui::Painter, r: Rect, frac: f32, color: Color32) {
    p.rect_filled(r, CornerRadius::same(1), color.gamma_multiply(0.22));
    let f = Rect::from_min_max(r.min, pos2(r.left() + r.width() * frac.clamp(0.0, 1.0), r.bottom()));
    p.rect_filled(f, CornerRadius::same(1), color);
}

fn sparkline(p: &egui::Painter, r: Rect, data: &[f32], color: Color32) {
    if data.len() < 2 {
        return;
    }
    let mut sorted = data.to_vec();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let p99 = sorted[(sorted.len() * 99 / 100).min(sorted.len() - 1)];
    let top = (p99 * 1.4).max(sorted[sorted.len() / 2] * 2.0).max(4.0);
    let step = r.width() / (data.len() - 1) as f32;
    let pts: Vec<Pos2> =
        data.iter().enumerate().map(|(i, v)| pos2(r.left() + i as f32 * step, r.bottom() - (v / top).clamp(0.0, 1.0) * r.height())).collect();
    // Soft fill under the line, then the line.
    let mut mesh = egui::Mesh::default();
    let fill = color.gamma_multiply(0.18);
    for (i, pt) in pts.iter().enumerate() {
        mesh.colored_vertex(*pt, fill);
        mesh.colored_vertex(pos2(pt.x, r.bottom()), fill);
        if i > 0 {
            let b = (i as u32 - 1) * 2;
            mesh.add_triangle(b, b + 1, b + 2);
            mesh.add_triangle(b + 1, b + 2, b + 3);
        }
    }
    p.add(Shape::mesh(mesh));
    p.add(Shape::line(pts, Stroke::new(1.5, color)));
}

/// How many entries come before the frame-time graph in the user's order. Counted from what is
/// drawn, since some stats are skipped when they have nothing to show.
fn graph_slot(s: &Settings, st: &Stats) -> usize {
    let mut before = s.clone();
    let n = s.ov_items.iter().position(|i| *i == OvItem::Graph).unwrap_or(s.ov_items.len());
    before.ov_items.truncate(n);
    entries(&before, st).len()
}

/// Draw the stats overlay and return the size it needs, in points.
pub fn draw_stats(ui: &mut egui::Ui, s: &Settings, st: &Stats) -> Vec2 {
    let p = ui.painter().clone();
    let k = s.ov_scale;
    let op = s.ov_opacity;
    let fade = |c: Color32| c.gamma_multiply(op);
    let pal = Palette::new(s);
    let shadow = s.ov_outline;
    let lf = if pal.t.mono_labels { FontId::monospace(11.0 * k) } else { FontId::proportional(11.0 * k) };
    let bars = s.ov_bars;
    let gw = s.ov_graph_w * k;
    let vf = FontId::monospace(14.0 * k);
    let pad = 7.0 * k;
    let es = entries(s, st);
    let graph = s.has(OvItem::Graph);
    let gi = graph_slot(s, st);
    let origin = ui.max_rect().min;

    // Measure first, then draw the background under everything.
    let mut size;
    let mut rows: Vec<(Rect, usize)> = Vec::new();
    let mut graph_rect: Option<Rect> = None;
    match s.ov_style {
        OverlayStyle::Bar => {
            let h = 22.0 * k;
            let mut x = pad;
            for i in 0..=es.len() {
                if graph && i == gi {
                    graph_rect = Some(Rect::from_min_size(pos2(x, 4.0 * k), vec2(gw, h - 8.0 * k)));
                    x += gw + 12.0 * k;
                }
                let Some(e) = es.get(i) else { break };
                let lw = if e.label.is_empty() { 0.0 } else { width(&p, &e.label, &lf) + 4.0 * k };
                let vw = width(&p, &e.value, &vf).max(width(&p, e.template, &vf));
                rows.push((Rect::from_min_size(pos2(x, 0.0), vec2(lw + vw, h)), i));
                x += lw + vw + 12.0 * k;
            }
            size = vec2((x - 12.0 * k + pad).max(40.0 * k), h);
        }
        OverlayStyle::Panel => {
            let rh = if bars { 23.0 } else { 19.0 } * k;
            let lw = es.iter().map(|e| width(&p, &e.label, &lf)).fold(0.0, f32::max);
            let vw = es.iter().map(|e| width(&p, &e.value, &vf).max(width(&p, e.template, &vf))).fold(0.0, f32::max);
            let w = (pad * 2.0 + lw + 14.0 * k + vw).max(if graph { gw + pad * 2.0 } else { 0.0 });
            let mut y = pad * 0.6;
            for i in 0..=es.len() {
                if graph && i == gi {
                    graph_rect = Some(Rect::from_min_size(pos2(pad, y + pad * 0.3), vec2(w - pad * 2.0, 34.0 * k)));
                    y += 34.0 * k + pad * 0.6;
                }
                if i < es.len() {
                    rows.push((Rect::from_min_size(pos2(pad, y), vec2(w - pad * 2.0, rh)), i));
                    y += rh;
                }
            }
            let h = y + pad * 0.6;
            size = vec2(w, h);
        }
    }
    let toast_h = 20.0 * k;
    if let Some(t) = &st.toast {
        size.x = size.x.max(width(&p, t, &lf) + pad * 2.0);
        size.y += toast_h;
    }

    let bg = Rect::from_min_size(origin, size);
    if s.ov_bg > 0.0 {
        let a = (s.ov_bg * op * 255.0) as u8;
        let c = pal.t.bg;
        p.rect_filled(bg, CornerRadius::same((6.0 * k) as u8), Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), a));
    }
    for (r, i) in &rows {
        let e = &es[*i];
        let r = r.translate(origin.to_vec2());
        match s.ov_style {
            OverlayStyle::Bar => {
                let mut x = r.left();
                if !e.label.is_empty() {
                    let lr = shadow_text(&p, pos2(x, r.center().y), Align2::LEFT_CENTER, &e.label, lf.clone(), fade(e.label_color), shadow);
                    x = lr.right() + 4.0 * k;
                }
                shadow_text(&p, pos2(x, r.center().y), Align2::LEFT_CENTER, &e.value, vf.clone(), fade(e.color), shadow);
                if let (true, Some(f)) = (bars, e.frac) {
                    let br = Rect::from_min_max(pos2(x, r.bottom() - 3.0 * k), pos2(r.right(), r.bottom() - 1.0 * k));
                    bar(&p, br, f, fade(e.label_color));
                }
            }
            OverlayStyle::Panel => {
                let cy = if bars { r.center().y - 2.0 * k } else { r.center().y };
                shadow_text(&p, pos2(r.left(), cy), Align2::LEFT_CENTER, &e.label, lf.clone(), fade(e.label_color), shadow);
                shadow_text(&p, pos2(r.right(), cy), Align2::RIGHT_CENTER, &e.value, vf.clone(), fade(e.color), shadow);
                if let (true, Some(f)) = (bars, e.frac) {
                    let br = Rect::from_min_max(pos2(r.left(), r.bottom() - 4.0 * k), pos2(r.right(), r.bottom() - 2.0 * k));
                    bar(&p, br, f, fade(e.label_color));
                }
            }
        }
    }
    if let Some(gr) = graph_rect {
        let gr = gr.translate(origin.to_vec2());
        let data: Vec<f32> = if st.graph.len() >= 2 {
            st.graph.clone()
        } else if st.preview {
            (0..60).map(|i| 7.0 + (i as f32 * 0.7).sin() * 1.2 + if i == 40 { 9.0 } else { 0.0 }).collect()
        } else {
            Vec::new()
        };
        p.line_segment([gr.left_bottom(), gr.right_bottom()], Stroke::new(1.0, fade(pal.t.label.gamma_multiply(0.4))));
        sparkline(&p, gr, &data, fade(pal.accent));
    }
    if let Some(t) = &st.toast {
        let y = origin.y + size.y - toast_h * 0.5;
        shadow_text(&p, pos2(origin.x + pad, y), Align2::LEFT_CENTER, t, lf.clone(), fade(pal.t.warn), shadow);
    }
    size
}

/// Draw the controller overlay inside `PAD_SIZE * scale`.
pub fn draw_pad(ui: &mut egui::Ui, s: &Settings, pad: &Pad, preview: bool) {
    let p = ui.painter().clone();
    let k = s.pad_scale;
    let op = s.pad_opacity;
    let o = ui.max_rect().min;
    let at = |x: f32, y: f32| o + vec2(x * k, y * k);
    let fade = |c: Color32| c.gamma_multiply(op);
    let pal = Palette::new(s);
    if !pad.connected {
        if preview {
            p.text(at(120.0, 75.0), Align2::CENTER_CENTER, "No controller found", FontId::proportional(13.0 * k), fade(pal.t.label));
        }
        return;
    }
    if s.pad_autohide_s > 0 && !preview && pad.last_input.is_none_or(|t| t.elapsed().as_secs() >= s.pad_autohide_s as u64) {
        return;
    }
    let ps = s.pad_style == PadStyle::PlayStation;
    let lit = fade(pal.t.text);
    let idle = fade(pal.t.label.gamma_multiply(0.75));
    let accent = fade(pal.accent);

    // Body
    let body = Rect::from_min_max(at(6.0, 34.0), at(234.0, 146.0));
    if s.pad_bg > 0.0 {
        let c = pal.t.bg;
        p.rect_filled(body, CornerRadius::same((34.0 * k) as u8), Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), (s.pad_bg * op * 255.0) as u8));
    }
    p.rect_stroke(body, CornerRadius::same((34.0 * k) as u8), Stroke::new(1.5 * k, idle), StrokeKind::Inside);

    // Triggers: bars that fill with pressure.
    let trigger = |x: f32, v: u8, name: &str| {
        let r = Rect::from_min_max(at(x, 4.0), at(x + 62.0, 15.0));
        p.rect_stroke(r, CornerRadius::same((3.0 * k) as u8), Stroke::new(1.0 * k, idle), StrokeKind::Inside);
        let f = v as f32 / 255.0;
        if f > 0.02 {
            let fr = Rect::from_min_max(r.min, pos2(r.left() + r.width() * f, r.bottom()));
            p.rect_filled(fr, CornerRadius::same((3.0 * k) as u8), accent);
        }
        p.text(r.center(), Align2::CENTER_CENTER, name, FontId::proportional(8.5 * k), if f > 0.5 { fade(Color32::BLACK) } else { lit });
    };
    trigger(18.0, pad.lt, if ps { "L2" } else { "LT" });
    trigger(160.0, pad.rt, if ps { "R2" } else { "RT" });
    // Bumpers
    let bumper = |x: f32, on: bool, name: &str| {
        let r = Rect::from_min_max(at(x, 19.0), at(x + 62.0, 30.0));
        if on {
            p.rect_filled(r, CornerRadius::same((5.0 * k) as u8), lit);
        } else {
            p.rect_stroke(r, CornerRadius::same((5.0 * k) as u8), Stroke::new(1.0 * k, idle), StrokeKind::Inside);
        }
        p.text(r.center(), Align2::CENTER_CENTER, name, FontId::proportional(8.5 * k), if on { fade(Color32::BLACK) } else { lit });
    };
    bumper(18.0, pad.down(controller::LSHOULDER), if ps { "L1" } else { "LB" });
    bumper(160.0, pad.down(controller::RSHOULDER), if ps { "R1" } else { "RB" });

    // Sticks: ring, plus a dot that follows the stick; filled when clicked in.
    let stick = |c: Pos2, x: i16, y: i16, click: bool| {
        p.circle_stroke(c, 19.0 * k, Stroke::new(1.5 * k, idle));
        let (sx, sy) = Pad::stick(x, y);
        let dot = c + vec2(sx * 11.0 * k, -sy * 11.0 * k);
        if click {
            p.circle_filled(dot, 8.0 * k, accent);
        } else {
            p.circle_filled(dot, 8.0 * k, lit.gamma_multiply(0.85));
        }
    };
    // D-pad: a plus with each arm lit when pressed.
    let dpad = |c: Pos2| {
        let arm = |dx: f32, dy: f32, on: bool| {
            let center = c + vec2(dx * 9.0 * k, dy * 9.0 * k);
            let r = Rect::from_center_size(center, vec2(9.0 * k, 9.0 * k));
            if on {
                p.rect_filled(r, CornerRadius::same((2.0 * k) as u8), lit);
            } else {
                p.rect_stroke(r, CornerRadius::same((2.0 * k) as u8), Stroke::new(1.0 * k, idle), StrokeKind::Inside);
            }
        };
        arm(0.0, -1.0, pad.down(controller::DPAD_UP));
        arm(0.0, 1.0, pad.down(controller::DPAD_DOWN));
        arm(-1.0, 0.0, pad.down(controller::DPAD_LEFT));
        arm(1.0, 0.0, pad.down(controller::DPAD_RIGHT));
    };
    let (ls, dp) = if ps { (at(92.0, 114.0), at(62.0, 72.0)) } else { (at(62.0, 72.0), at(92.0, 114.0)) };
    stick(ls, pad.lx, pad.ly, pad.down(controller::LTHUMB));
    stick(at(148.0, 114.0), pad.rx, pad.ry, pad.down(controller::RTHUMB));
    dpad(dp);

    // Face buttons: Xbox letters and colours, or PlayStation shapes.
    let face = |dx: f32, dy: f32, mask: u16, color: Color32, glyph: u8| {
        let c = at(180.0, 72.0) + vec2(dx * 16.0 * k, dy * 16.0 * k);
        let r = 8.5 * k;
        let on = pad.down(mask);
        let col = fade(color);
        if on {
            p.circle_filled(c, r, col);
        } else {
            p.circle_stroke(c, r, Stroke::new(1.5 * k, col));
        }
        let ink = if on { fade(Color32::BLACK) } else { col };
        let g = 3.8 * k;
        let st = Stroke::new(1.4 * k, ink);
        if !ps {
            let letter = ["A", "B", "X", "Y"][glyph as usize];
            p.text(c, Align2::CENTER_CENTER, letter, FontId::proportional(10.0 * k), ink);
        } else {
            match glyph {
                0 => {
                    p.line_segment([c + vec2(-g, -g), c + vec2(g, g)], st);
                    p.line_segment([c + vec2(-g, g), c + vec2(g, -g)], st);
                }
                1 => {
                    p.circle_stroke(c, g, st);
                }
                2 => {
                    p.rect_stroke(Rect::from_center_size(c, vec2(g * 2.0, g * 2.0)), CornerRadius::ZERO, st, StrokeKind::Middle);
                }
                _ => {
                    let pts = vec![c + vec2(0.0, -g * 1.1), c + vec2(g, g * 0.8), c + vec2(-g, g * 0.8), c + vec2(0.0, -g * 1.1)];
                    p.add(Shape::line(pts, st));
                }
            }
        }
    };
    let (ca, cb, cx, cy) = if ps {
        (Color32::from_rgb(124, 178, 232), Color32::from_rgb(255, 102, 102), Color32::from_rgb(240, 140, 210), Color32::from_rgb(64, 226, 160))
    } else {
        (Color32::from_rgb(106, 190, 48), Color32::from_rgb(232, 72, 60), Color32::from_rgb(44, 142, 226), Color32::from_rgb(245, 196, 30))
    };
    face(0.0, 1.0, controller::A, ca, 0);
    face(1.0, 0.0, controller::B, cb, 1);
    face(-1.0, 0.0, controller::X, cx, 2);
    face(0.0, -1.0, controller::Y, cy, 3);

    // View / Menu (Share / Options)
    let small = |x: f32, on: bool| {
        let r = Rect::from_center_size(at(x, 70.0), vec2(13.0 * k, 7.0 * k));
        if on {
            p.rect_filled(r, CornerRadius::same((3.5 * k) as u8), lit);
        } else {
            p.rect_stroke(r, CornerRadius::same((3.5 * k) as u8), Stroke::new(1.0 * k, idle), StrokeKind::Inside);
        }
    };
    small(106.0, pad.down(controller::BACK));
    small(134.0, pad.down(controller::START));
}

/// Where an overlay goes: anchored inside the game's monitor, `dx`/`dy` points in from the edge.
pub fn position(mon: &crate::win::Rect, dpi: u32, win_w: i32, win_h: i32, anchor: crate::settings::Anchor, dx: f32, dy: f32) -> (i32, i32) {
    let scale = dpi as f32 / 96.0;
    let (fx, fy) = anchor.frac();
    let free_w = (mon.w() - win_w) as f32;
    let free_h = (mon.h() - win_h) as f32;
    // Offsets push inward from the anchored edge; centred anchors use them as a shift.
    let ox = if fx == 0.0 { dx } else if fx == 1.0 { -dx } else { dx };
    let oy = if fy == 0.0 { dy } else if fy == 1.0 { -dy } else { dy };
    let x = mon.left as f32 + free_w * fx + ox * scale;
    let y = mon.top as f32 + free_h * fy + oy * scale;
    (x.round() as i32, y.round() as i32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Anchor;
    use crate::win::Rect as R;

    #[test]
    fn graph_follows_the_list_order() {
        let mut s = Settings::default();
        let st = Stats { fps: Some(60.0), ..Default::default() };
        s.ov_items = vec![OvItem::Graph, OvItem::Fps, OvItem::Ram];
        assert_eq!(graph_slot(&s, &st), 0);
        s.move_item(0, 1);
        assert_eq!(graph_slot(&s, &st), entries(&Settings { ov_items: vec![OvItem::Fps], ..s.clone() }, &st).len());
    }

    #[test]
    fn anchors_place_inside_the_monitor() {
        let m = R { left: 0, top: 0, right: 1920, bottom: 1080 };
        assert_eq!(position(&m, 96, 300, 30, Anchor::TopLeft, 12.0, 12.0), (12, 12));
        assert_eq!(position(&m, 96, 300, 30, Anchor::BottomRight, 12.0, 12.0), (1920 - 300 - 12, 1080 - 30 - 12));
        assert_eq!(position(&m, 144, 300, 30, Anchor::TopRight, 10.0, 10.0), (1920 - 300 - 15, 15));
        let second = R { left: 1920, top: -319, right: 3383, bottom: 595 };
        assert_eq!(position(&second, 96, 100, 100, Anchor::Center, 0.0, 0.0), (1920 + 682, -319 + 407));
    }

    #[test]
    fn entries_follow_settings() {
        let mut s = Settings::default();
        s.ov_items = vec![OvItem::Fps, OvItem::Lows, OvItem::FrameGen];
        let st = Stats { fps: Some(216.0), low1: Some(35.0), low01: Some(20.0), fg: Some(("DLSS MFG ×4".into(), 54.0)), ..Default::default() };
        let e = entries(&s, &st);
        let labels: Vec<&str> = e.iter().map(|e| e.label.as_str()).collect();
        assert_eq!(labels, ["FPS", "1%", "0.1%", "DLSS MFG ×4"]);
        assert_eq!(e[0].value, "216");
        assert_eq!(e[3].value, "54 base");
        // No frame generation running: the entry is left out rather than shown empty.
        let e2 = entries(&s, &Stats { fps: Some(60.0), ..Default::default() });
        assert_eq!(e2.len(), 3);
        // A running benchmark is always shown first.
        let e3 = entries(&s, &Stats { rec: Some(65.0), ..Default::default() });
        assert_eq!((e3[0].label.as_str(), e3[0].value.as_str()), ("REC", "01:05"));
    }
}
