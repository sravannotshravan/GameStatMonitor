//! Settings for the in-game overlays, the benchmark and the hotkeys.
//! Saved as plain `key = value` lines in `settings.txt` next to the exe.

use std::path::PathBuf;

/// Where an overlay sits on the game's screen.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Anchor {
    TopLeft,
    Top,
    TopRight,
    Left,
    Center,
    Right,
    BottomLeft,
    Bottom,
    BottomRight,
}

impl Anchor {
    pub const ALL: [Anchor; 9] = [
        Anchor::TopLeft,
        Anchor::Top,
        Anchor::TopRight,
        Anchor::Left,
        Anchor::Center,
        Anchor::Right,
        Anchor::BottomLeft,
        Anchor::Bottom,
        Anchor::BottomRight,
    ];
    pub fn id(self) -> &'static str {
        match self {
            Anchor::TopLeft => "top_left",
            Anchor::Top => "top",
            Anchor::TopRight => "top_right",
            Anchor::Left => "left",
            Anchor::Center => "center",
            Anchor::Right => "right",
            Anchor::BottomLeft => "bottom_left",
            Anchor::Bottom => "bottom",
            Anchor::BottomRight => "bottom_right",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Anchor::TopLeft => "Top left",
            Anchor::Top => "Top centre",
            Anchor::TopRight => "Top right",
            Anchor::Left => "Middle left",
            Anchor::Center => "Centre",
            Anchor::Right => "Middle right",
            Anchor::BottomLeft => "Bottom left",
            Anchor::Bottom => "Bottom centre",
            Anchor::BottomRight => "Bottom right",
        }
    }
    /// Horizontal and vertical position as fractions of the free space (0 = left/top).
    pub fn frac(self) -> (f32, f32) {
        match self {
            Anchor::TopLeft => (0.0, 0.0),
            Anchor::Top => (0.5, 0.0),
            Anchor::TopRight => (1.0, 0.0),
            Anchor::Left => (0.0, 0.5),
            Anchor::Center => (0.5, 0.5),
            Anchor::Right => (1.0, 0.5),
            Anchor::BottomLeft => (0.0, 1.0),
            Anchor::Bottom => (0.5, 1.0),
            Anchor::BottomRight => (1.0, 1.0),
        }
    }
    fn from_id(s: &str) -> Option<Anchor> {
        Anchor::ALL.into_iter().find(|a| a.id() == s)
    }
}

/// Where the stats are shown while a game runs; chosen in the setup window.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum View {
    /// The full dashboard on a second screen.
    Dashboard,
    /// Only the overlay on the game's screen; needs no second screen.
    Overlay,
    /// The dashboard while a second screen is connected, otherwise the overlay.
    Auto,
}

impl View {
    /// What to show right now: never `Auto`.
    pub fn resolve(self, second_screen: bool) -> View {
        match self {
            View::Auto if second_screen => View::Dashboard,
            View::Auto => View::Overlay,
            v => v,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            View::Dashboard => "Second-screen dashboard",
            View::Overlay => "On-screen overlay",
            View::Auto => "Automatic: dashboard with a second screen, overlay without",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum OverlayStyle {
    /// One compact line, like a status bar.
    Bar,
    /// A small panel with one stat per row and an optional frame-time graph.
    Panel,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PadStyle {
    Xbox,
    PlayStation,
}

/// The stats the in-game overlay can show, in display order.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum OvItem {
    Fps,
    Lows,
    FrameTime,
    FrameGen,
    Graph,
    Gpu,
    GpuName,
    GpuPower,
    GpuClock,
    Vram,
    Cpu,
    Ram,
    Latency,
    Clock,
}

pub const OV_ITEMS: [OvItem; 14] = [
    OvItem::Fps,
    OvItem::Lows,
    OvItem::FrameTime,
    OvItem::FrameGen,
    OvItem::Graph,
    OvItem::Gpu,
    OvItem::GpuName,
    OvItem::GpuPower,
    OvItem::GpuClock,
    OvItem::Vram,
    OvItem::Cpu,
    OvItem::Ram,
    OvItem::Latency,
    OvItem::Clock,
];

impl OvItem {
    pub fn id(self) -> &'static str {
        match self {
            OvItem::Fps => "fps",
            OvItem::Lows => "lows",
            OvItem::FrameTime => "frametime",
            OvItem::FrameGen => "framegen",
            OvItem::Graph => "graph",
            OvItem::Gpu => "gpu",
            OvItem::GpuName => "gpu_name",
            OvItem::GpuPower => "gpu_power",
            OvItem::GpuClock => "gpu_clock",
            OvItem::Vram => "vram",
            OvItem::Cpu => "cpu",
            OvItem::Ram => "ram",
            OvItem::Latency => "latency",
            OvItem::Clock => "clock",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            OvItem::Fps => "FPS",
            OvItem::Lows => "1% and 0.1% lows",
            OvItem::FrameTime => "Frame time",
            OvItem::FrameGen => "Frame generation",
            OvItem::Graph => "Frame-time graph",
            OvItem::Gpu => "GPU load and temperature",
            OvItem::GpuName => "Graphics card in use",
            OvItem::GpuPower => "GPU power",
            OvItem::GpuClock => "GPU clock",
            OvItem::Vram => "Graphics memory (VRAM)",
            OvItem::Cpu => "CPU load and temperature",
            OvItem::Ram => "Memory (RAM)",
            OvItem::Latency => "Display latency",
            OvItem::Clock => "Time of day",
        }
    }
    fn from_id(s: &str) -> Option<OvItem> {
        OV_ITEMS.into_iter().find(|i| i.id() == s)
    }
}

/// Hotkey choices offered in the settings panel. Any `Ctrl+Alt+Shift+Win+Key` text also works
/// when typed into `settings.txt`.
pub const HOTKEY_CHOICES: [&str; 16] = [
    "Ctrl+Shift+F9",
    "Ctrl+Shift+F10",
    "Ctrl+Shift+F11",
    "Ctrl+Shift+F12",
    "Ctrl+Shift+O",
    "Ctrl+Shift+P",
    "Ctrl+Shift+B",
    "Ctrl+Shift+R",
    "Ctrl+Alt+R",
    "Ctrl+Alt+O",
    "Ctrl+Alt+P",
    "Ctrl+Alt+B",
    "F9",
    "F10",
    "F11",
    "Scroll Lock",
];

pub const BENCH_CHOICES: [u32; 5] = [0, 30, 60, 120, 300];
pub const FPS_CHOICES: [u32; 4] = [30, 60, 120, 144];

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub view: View,
    /// The setup window has been answered (or closed).
    pub setup_done: bool,
    /// Keep the background watcher running, so stats open when a game starts.
    pub watch: bool,
    // Stats overlay. Drawn into recordings (rec_stats) after the session; `ov_enabled` also
    // shows it live on the game screen.
    pub ov_enabled: bool,
    pub ov_anchor: Anchor,
    pub ov_dx: f32,
    pub ov_dy: f32,
    pub ov_scale: f32,
    pub ov_opacity: f32,
    pub ov_bg: f32,
    pub ov_style: OverlayStyle,
    pub ov_items: Vec<OvItem>,
    /// Colour theme id (see `overlay::THEMES`).
    pub ov_theme: String,
    /// Replaces the theme's accent colour (FPS, graph, bars) when set.
    pub ov_accent: Option<[u8; 3]>,
    /// Thin load bars under GPU, CPU, VRAM and RAM.
    pub ov_bars: bool,
    /// Frame-time graph width at scale 1, in points.
    pub ov_graph_w: f32,
    /// Outline text so it reads on bright scenes.
    pub ov_outline: bool,
    // Controller overlay
    pub pad_enabled: bool,
    pub pad_anchor: Anchor,
    pub pad_dx: f32,
    pub pad_dy: f32,
    pub pad_scale: f32,
    pub pad_opacity: f32,
    pub pad_bg: f32,
    pub pad_style: PadStyle,
    /// Hide the controller overlay after this many seconds without input (0 = never).
    pub pad_autohide_s: u32,
    // Both overlays
    /// Show the overlays in screenshots and recordings (off = hidden from capture).
    pub capture_visible: bool,
    /// Keep the overlays off in games that ship a kernel anti-cheat.
    pub block_with_anticheat: bool,
    // Benchmark
    /// Run length in seconds; 0 = until the hotkey is pressed again.
    pub bench_seconds: u32,
    // Hotkeys
    pub hk_overlay: String,
    pub hk_pad: String,
    pub hk_bench: String,
    pub hk_record: String,
    // Recording
    /// "auto" or an FFmpeg encoder id such as "hevc_nvenc".
    pub rec_encoder: String,
    pub rec_fps: u32,
    /// Constant-quality level, 16 (best, big) to 34 (small).
    pub rec_quality: u32,
    pub rec_audio: bool,
    /// Show the start-recording dialog before each recording, even from the hotkey.
    pub rec_ask: bool,
    /// Which overlays appear in recordings (last choice in the dialog).
    pub rec_stats: bool,
    pub rec_pad: bool,
    // Dashboard
    /// "auto" (first non-primary screen) or a screen index from `win::monitors()`.
    pub dash_screen: String,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            view: View::Dashboard,
            setup_done: false,
            watch: true,
            ov_enabled: false,
            ov_anchor: Anchor::TopLeft,
            ov_dx: 12.0,
            ov_dy: 12.0,
            ov_scale: 1.0,
            ov_opacity: 0.95,
            ov_bg: 0.45,
            ov_style: OverlayStyle::Bar,
            ov_items: vec![OvItem::Fps, OvItem::Lows, OvItem::FrameGen, OvItem::Gpu, OvItem::Cpu, OvItem::Vram, OvItem::Ram],
            ov_theme: "midnight".into(),
            ov_accent: None,
            ov_bars: false,
            ov_graph_w: 90.0,
            ov_outline: true,
            pad_enabled: false,
            pad_anchor: Anchor::BottomLeft,
            pad_dx: 24.0,
            pad_dy: 24.0,
            pad_scale: 1.0,
            pad_opacity: 0.95,
            pad_bg: 0.35,
            pad_style: PadStyle::Xbox,
            pad_autohide_s: 0,
            capture_visible: true,
            block_with_anticheat: true,
            bench_seconds: 60,
            hk_overlay: "Ctrl+Shift+F9".into(),
            hk_pad: "Ctrl+Shift+F10".into(),
            hk_bench: "Ctrl+Shift+F11".into(),
            hk_record: "Ctrl+Shift+F12".into(),
            rec_encoder: "auto".into(),
            rec_fps: 60,
            rec_quality: 23,
            rec_audio: true,
            rec_ask: false,
            rec_stats: true,
            rec_pad: true,
            dash_screen: "auto".into(),
        }
    }
}

fn parse_hex(v: &str) -> Option<[u8; 3]> {
    let h = v.trim_start_matches('#');
    if h.len() != 6 {
        return None;
    }
    let n = u32::from_str_radix(h, 16).ok()?;
    Some([(n >> 16) as u8, (n >> 8) as u8, n as u8])
}

fn path() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("settings.txt")))
        .unwrap_or_else(|| PathBuf::from("settings.txt"))
}

impl Settings {
    pub fn load() -> Self {
        let text = std::fs::read_to_string(path()).unwrap_or_default();
        Self::parse(&text)
    }

    pub fn parse(text: &str) -> Self {
        let mut s = Settings::default();
        let b = |v: &str| v == "1" || v.eq_ignore_ascii_case("true");
        let f = |v: &str, d: f32, lo: f32, hi: f32| v.parse::<f32>().map(|x| x.clamp(lo, hi)).unwrap_or(d);
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            let (k, v) = (k.trim(), v.trim());
            match k {
                "view" => s.view = match v {
                    "overlay" => View::Overlay,
                    "auto" => View::Auto,
                    _ => View::Dashboard,
                },
                "setup_done" => s.setup_done = b(v),
                "watch" => s.watch = b(v),
                "overlay.enabled" => s.ov_enabled = b(v),
                "overlay.anchor" => s.ov_anchor = Anchor::from_id(v).unwrap_or(s.ov_anchor),
                "overlay.offset_x" => s.ov_dx = f(v, s.ov_dx, -2000.0, 2000.0),
                "overlay.offset_y" => s.ov_dy = f(v, s.ov_dy, -2000.0, 2000.0),
                "overlay.scale" => s.ov_scale = f(v, s.ov_scale, 0.5, 3.0),
                "overlay.opacity" => s.ov_opacity = f(v, s.ov_opacity, 0.1, 1.0),
                "overlay.background" => s.ov_bg = f(v, s.ov_bg, 0.0, 1.0),
                "overlay.style" => s.ov_style = if v == "panel" { OverlayStyle::Panel } else { OverlayStyle::Bar },
                "overlay.items" => {
                    s.ov_items.clear();
                    for i in v.split(',').filter_map(|i| OvItem::from_id(i.trim())) {
                        s.set_item(i, true); // skips repeats
                    }
                }
                "controller.enabled" => s.pad_enabled = b(v),
                "controller.anchor" => s.pad_anchor = Anchor::from_id(v).unwrap_or(s.pad_anchor),
                "controller.offset_x" => s.pad_dx = f(v, s.pad_dx, -2000.0, 2000.0),
                "controller.offset_y" => s.pad_dy = f(v, s.pad_dy, -2000.0, 2000.0),
                "controller.scale" => s.pad_scale = f(v, s.pad_scale, 0.5, 3.0),
                "controller.opacity" => s.pad_opacity = f(v, s.pad_opacity, 0.1, 1.0),
                "controller.background" => s.pad_bg = f(v, s.pad_bg, 0.0, 1.0),
                "controller.style" => s.pad_style = if v == "playstation" { PadStyle::PlayStation } else { PadStyle::Xbox },
                "controller.autohide_seconds" => s.pad_autohide_s = v.parse().unwrap_or(0).min(600),
                "capture_visible" => s.capture_visible = b(v),
                "block_with_anticheat" => s.block_with_anticheat = b(v),
                "benchmark.seconds" => s.bench_seconds = v.parse().unwrap_or(60).min(3600),
                "hotkey.overlay" => s.hk_overlay = v.to_string(),
                "hotkey.controller" => s.hk_pad = v.to_string(),
                "hotkey.benchmark" => s.hk_bench = v.to_string(),
                "hotkey.record" => s.hk_record = v.to_string(),
                "overlay.theme" => s.ov_theme = v.to_string(),
                "overlay.accent" => s.ov_accent = parse_hex(v),
                "overlay.bars" => s.ov_bars = b(v),
                "overlay.graph_width" => s.ov_graph_w = f(v, s.ov_graph_w, 40.0, 400.0),
                "overlay.outline" => s.ov_outline = b(v),
                "record.encoder" => s.rec_encoder = v.to_string(),
                "record.fps" => s.rec_fps = v.parse().unwrap_or(60).clamp(10, 240),
                "record.quality" => s.rec_quality = v.parse().unwrap_or(23).clamp(10, 40),
                "record.audio" => s.rec_audio = b(v),
                "record.ask" => s.rec_ask = b(v),
                "record.stats_overlay" => s.rec_stats = b(v),
                "record.controller_overlay" => s.rec_pad = b(v),
                "dashboard.screen" => s.dash_screen = v.to_string(),
                _ => {}
            }
        }
        s
    }

    pub fn to_text(&self) -> String {
        let b = |v: bool| if v { "1" } else { "0" };
        let items: Vec<&str> = self.ov_items.iter().map(|i| i.id()).collect();
        let mut t = String::from("# Game Stat Monitor settings. Edited by the dashboard; safe to edit by hand.\n");
        let mut kv = |k: &str, v: String| t += &format!("{k} = {v}\n");
        kv("view", match self.view {
            View::Overlay => "overlay",
            View::Auto => "auto",
            View::Dashboard => "dashboard",
        }
        .into());
        kv("setup_done", b(self.setup_done).into());
        kv("watch", b(self.watch).into());
        kv("overlay.enabled", b(self.ov_enabled).into());
        kv("overlay.anchor", self.ov_anchor.id().into());
        kv("overlay.offset_x", format!("{:.0}", self.ov_dx));
        kv("overlay.offset_y", format!("{:.0}", self.ov_dy));
        kv("overlay.scale", format!("{:.2}", self.ov_scale));
        kv("overlay.opacity", format!("{:.2}", self.ov_opacity));
        kv("overlay.background", format!("{:.2}", self.ov_bg));
        kv("overlay.style", if self.ov_style == OverlayStyle::Panel { "panel" } else { "bar" }.into());
        kv("overlay.items", items.join(","));
        kv("controller.enabled", b(self.pad_enabled).into());
        kv("controller.anchor", self.pad_anchor.id().into());
        kv("controller.offset_x", format!("{:.0}", self.pad_dx));
        kv("controller.offset_y", format!("{:.0}", self.pad_dy));
        kv("controller.scale", format!("{:.2}", self.pad_scale));
        kv("controller.opacity", format!("{:.2}", self.pad_opacity));
        kv("controller.background", format!("{:.2}", self.pad_bg));
        kv("controller.style", if self.pad_style == PadStyle::PlayStation { "playstation" } else { "xbox" }.into());
        kv("controller.autohide_seconds", self.pad_autohide_s.to_string());
        kv("capture_visible", b(self.capture_visible).into());
        kv("block_with_anticheat", b(self.block_with_anticheat).into());
        kv("benchmark.seconds", self.bench_seconds.to_string());
        kv("hotkey.overlay", self.hk_overlay.clone());
        kv("hotkey.controller", self.hk_pad.clone());
        kv("hotkey.benchmark", self.hk_bench.clone());
        kv("hotkey.record", self.hk_record.clone());
        kv("overlay.theme", self.ov_theme.clone());
        kv("overlay.accent", self.ov_accent.map(|c| format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])).unwrap_or_default());
        kv("overlay.bars", b(self.ov_bars).into());
        kv("overlay.graph_width", format!("{:.0}", self.ov_graph_w));
        kv("overlay.outline", b(self.ov_outline).into());
        kv("record.encoder", self.rec_encoder.clone());
        kv("record.fps", self.rec_fps.to_string());
        kv("record.quality", self.rec_quality.to_string());
        kv("record.audio", b(self.rec_audio).into());
        kv("record.ask", b(self.rec_ask).into());
        kv("record.stats_overlay", b(self.rec_stats).into());
        kv("record.controller_overlay", b(self.rec_pad).into());
        kv("dashboard.screen", self.dash_screen.clone());
        t
    }

    pub fn save(&self) {
        // Written beside the file and renamed over it: the watcher and other windows read it
        // while running and must never see it half written.
        let tmp = path().with_extension(format!("{}.tmp", std::process::id()));
        if std::fs::write(&tmp, self.to_text()).and_then(|_| std::fs::rename(&tmp, path())).is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
    }

    /// When the settings file last changed, to pick up edits made by another window.
    pub fn modified() -> Option<std::time::SystemTime> {
        std::fs::metadata(path()).and_then(|m| m.modified()).ok()
    }

    /// Apply the setup window's choice.
    pub fn choose(&mut self, v: View) {
        // The overlay is the whole point of overlay mode; going back to the dashboard restores
        // the clean game screen unless the live overlay was already on beside a dashboard.
        if v != View::Dashboard {
            self.ov_enabled = true;
        } else if self.view != View::Dashboard {
            self.ov_enabled = false;
        }
        self.view = v;
        self.setup_done = true;
    }

    pub fn has(&self, item: OvItem) -> bool {
        self.ov_items.contains(&item)
    }

    /// Show or hide an overlay item, keeping the canonical order.
    pub fn move_item(&mut self, from: usize, to: usize) {
        if from < self.ov_items.len() {
            let i = self.ov_items.remove(from);
            self.ov_items.insert(to.min(self.ov_items.len()), i);
        }
    }

    pub fn set_item(&mut self, item: OvItem, on: bool) {
        if on && !self.has(item) {
            self.ov_items.push(item); // last; the list's order is the user's
        } else if !on {
            self.ov_items.retain(|i| *i != item);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips() {
        let mut s = Settings::default();
        s.ov_anchor = Anchor::BottomRight;
        s.ov_style = OverlayStyle::Panel;
        s.set_item(OvItem::Graph, true);
        s.pad_enabled = true;
        s.pad_style = PadStyle::PlayStation;
        s.hk_bench = "F10".into();
        s.ov_accent = Some([255, 0, 128]);
        s.ov_theme = "neon".into();
        s.rec_encoder = "av1_nvenc".into();
        let back = Settings::parse(&s.to_text());
        assert_eq!(back.ov_anchor, Anchor::BottomRight);
        assert_eq!(back.ov_style, OverlayStyle::Panel);
        assert!(back.has(OvItem::Graph));
        assert_eq!(back.ov_items, s.ov_items);
        assert!(back.pad_enabled && back.pad_style == PadStyle::PlayStation);
        assert_eq!(back.hk_bench, "F10");
        assert_eq!(back.ov_accent, Some([255, 0, 128]));
        assert_eq!(back.ov_theme, "neon");
        assert_eq!(back.rec_encoder, "av1_nvenc");
    }

    #[test]
    fn stat_order_is_kept() {
        let mut s = Settings::default();
        assert!(s.has(OvItem::Ram));
        s.ov_items = vec![OvItem::Fps, OvItem::Gpu, OvItem::Cpu];
        s.set_item(OvItem::Ram, true);
        s.move_item(3, 0);
        s.set_item(OvItem::Gpu, false);
        let want = [OvItem::Ram, OvItem::Fps, OvItem::Cpu];
        assert_eq!(s.ov_items, want);
        assert_eq!(Settings::parse(&s.to_text()).ov_items, want);
        assert_eq!(Settings::parse("overlay.items = ram,fps,ram,bogus").ov_items, [OvItem::Ram, OvItem::Fps]);
        s.move_item(9, 0); // out of range: ignored
        assert_eq!(s.ov_items, want);
    }

    #[test]
    fn setup_choice_is_saved() {
        let mut s = Settings::default();
        assert!(!s.setup_done && s.watch && s.view == View::Dashboard);
        s.choose(View::Overlay);
        s.watch = false;
        let mut back = Settings::parse(&s.to_text());
        assert!(back.setup_done && !back.watch && back.ov_enabled && back.view == View::Overlay);
        back.choose(View::Dashboard);
        assert!(!back.ov_enabled && back.view == View::Dashboard);
        // Choosing the dashboard again keeps a live overlay switched on beside it.
        back.ov_enabled = true;
        back.choose(View::Dashboard);
        assert!(back.ov_enabled);
    }

    #[test]
    fn auto_view_follows_the_second_screen() {
        assert_eq!((View::Auto.resolve(true), View::Auto.resolve(false)), (View::Dashboard, View::Overlay));
        assert_eq!((View::Overlay.resolve(true), View::Dashboard.resolve(false)), (View::Overlay, View::Dashboard));
        let mut s = Settings::default();
        s.choose(View::Auto);
        let mut back = Settings::parse(&s.to_text());
        assert!(back.view == View::Auto && back.ov_enabled);
        back.choose(View::Dashboard);
        assert!(!back.ov_enabled);
    }

    #[test]
    fn bad_values_fall_back() {
        let s = Settings::parse("overlay.scale = 99\noverlay.anchor = nowhere\nbenchmark.seconds = x\n");
        assert_eq!(s.ov_scale, 3.0);
        assert_eq!(s.ov_anchor, Anchor::TopLeft);
        assert_eq!(s.bench_seconds, 60);
    }
}
