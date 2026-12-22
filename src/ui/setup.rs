//! The setup wizard: where the stats go, then every other setting a page at a time, then a
//! summary. Nothing is saved until Finish. Shown on first run, and again from Settings > General.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui::{self, Align2, Color32, CornerRadius, Pos2, Rect, RichText, Stroke, StrokeKind, TextureHandle, Vec2, pos2, vec2};

use super::studio::{anchor_picker, stats_list, swatch, video_preview};
use super::{BG, C_CPU, C_FPS, C_GPU, C_MEM, DIM, EDGE, GOOD, PANEL, TEXT, mono, text};
use crate::overlay::{self, Stats};
use crate::recorder;
use crate::settings::{BENCH_CHOICES, FPS_CHOICES, HOTKEY_CHOICES, OvItem, OverlayStyle, PadStyle, Settings, View};
use crate::win;

const TITLE: &str = "Game Stat Monitor setup";
const SIZE: Vec2 = vec2(1080.0, 636.0);
/// What the watcher does and doesn't do; keep it true when changing `watcher.rs`.
pub(super) const WATCHER_NOTE: &str = "The watcher only checks every 2 seconds whether the window in front is a game. It takes no screenshots, works completely offline, and never changes your games or reads their memory. It uses about 20 MB of memory and almost no processor time.";
const WARN: Color32 = Color32::from_rgb(250, 176, 5);
const BODY: Color32 = Color32::from_rgb(178, 186, 198);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Step {
    View,
    Overlay,
    Controller,
    Recording,
    Shortcuts,
    General,
    Summary,
}

const STEPS: [(Step, &str); 7] = [
    (Step::View, "View"),
    (Step::Overlay, "Overlay"),
    (Step::Controller, "Controller"),
    (Step::Recording, "Recording"),
    (Step::Shortcuts, "Shortcuts"),
    (Step::General, "General"),
    (Step::Summary, "Finish"),
];

/// Recording quality presets: (name, encoder quality level).
const QUALITY: [(&str, u32); 3] = [("High (bigger files)", 19), ("Balanced", 23), ("Small files", 28)];

/// The recording test: tries encoders in the background, best match first.
#[derive(Clone, Default)]
enum Test {
    #[default]
    Idle,
    Running,
    Works(&'static str, f32),
    Failed,
}

struct Setup {
    /// The choices so far; saved by Finish.
    s: Settings,
    step: usize,
    /// Furthest page reached, so the page names above can be clicked to go back and forth.
    reached: usize,
    preview_size: Vec2,
    test: Arc<Mutex<Test>>,
    /// Encoder detection has finished (it runs FFmpeg, so not on this thread).
    detected: Arc<std::sync::atomic::AtomicBool>,
    overlay_img: TextureHandle,
    dash_img: TextureHandle,
    logo: TextureHandle,
    second: bool,
    checked: Instant,
    done: Option<View>,
}

fn load_image(ctx: &egui::Context, name: &str, png: &[u8]) -> TextureHandle {
    let d = eframe::icon_data::from_png_bytes(png).expect("bundled image");
    let img = egui::ColorImage::from_rgba_unmultiplied([d.width as usize, d.height as usize], &d.rgba);
    // The logo is drawn far smaller than its file; mipmaps keep it smooth.
    let opts = egui::TextureOptions { mipmap_mode: Some(egui::TextureFilter::Linear), ..egui::TextureOptions::LINEAR };
    ctx.load_texture(name, img, opts)
}

pub fn run() {
    if !win::single_instance("Local\\GameStatMonitorSetup") {
        return;
    }
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_icon(super::app_icon()).with_title(TITLE).with_inner_size(SIZE).with_resizable(false).with_maximize_button(false),
        renderer: eframe::Renderer::Glow,
        centered: true,
        ..Default::default()
    };
    let _ = eframe::run_native(
        TITLE,
        opts,
        Box::new(|cc| {
            let mut v = egui::Visuals::dark();
            v.panel_fill = BG;
            v.override_text_color = Some(TEXT);
            v.selection.bg_fill = C_FPS.gamma_multiply(0.45);
            cc.egui_ctx.set_visuals(v);
            cc.egui_ctx.all_styles_mut(|st| {
                st.text_styles.insert(egui::TextStyle::Body, egui::FontId::proportional(15.0));
                st.text_styles.insert(egui::TextStyle::Button, egui::FontId::proportional(15.0));
                st.spacing.item_spacing = vec2(10.0, 8.0);
                st.spacing.interact_size.y = 24.0;
            });
            let detected = Arc::new(std::sync::atomic::AtomicBool::new(false));
            let (d, ctx) = (detected.clone(), cc.egui_ctx.clone());
            std::thread::spawn(move || {
                recorder::available_encoders();
                d.store(true, std::sync::atomic::Ordering::Release);
                ctx.request_repaint();
            });
            // `GSM_SETUP_STEP=n` opens on a page, for checking the layout.
            let step = std::env::var("GSM_SETUP_STEP").ok().and_then(|v| v.parse::<usize>().ok()).unwrap_or(0).min(STEPS.len() - 1);
            Ok(Box::new(Setup {
                s: Settings::load(),
                step,
                reached: step,
                preview_size: vec2(100.0, 10.0),
                test: Arc::default(),
                detected,
                overlay_img: load_image(&cc.egui_ctx, "setup-overlay", include_bytes!("../../assets/overlay.png")),
                dash_img: load_image(&cc.egui_ctx, "setup-dashboard", include_bytes!("../../assets/dashboard.png")),
                logo: load_image(&cc.egui_ctx, "setup-logo", include_bytes!("../../assets/icon.png")),
                second: win::target_monitor().is_some(),
                checked: Instant::now(),
                done: None,
            }))
        }),
    );
}

impl eframe::App for Setup {
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        // Closed without choosing: keep things as they are and don't ask at every sign-in.
        let mut s = Settings::load();
        if !s.setup_done {
            s.setup_done = true;
            // Nothing was agreed to, so nothing starts with Windows.
            s.watch = false;
            s.save();
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if self.checked.elapsed() > Duration::from_secs(1) {
            self.checked = Instant::now();
            self.second = win::target_monitor().is_some();
        }
        ctx.request_repaint_after(Duration::from_secs(1)); // notices a screen being plugged in
        let full = ui.max_rect();
        ui.painter().rect_filled(full, CornerRadius::ZERO, BG);
        match self.done {
            None => self.wizard(ui, full),
            Some(v) => self.finished(ui, full, v),
        }
    }
}

impl Setup {
    fn wizard(&mut self, ui: &mut egui::Ui, full: Rect) {
        self.steps(ui, Rect::from_min_size(full.min, vec2(full.width(), 46.0)));
        let head = pos2(full.left() + 28.0, full.top() + 72.0);
        let step = STEPS[self.step].0;
        if step == Step::View {
            self.choose(ui, full);
            return;
        }
        let (title, sub) = match step {
            Step::Overlay if self.s.view == View::Overlay => ("Set up your overlay", "The same look is used on your game screen and in your recordings."),
            Step::Overlay if self.s.view == View::Auto => ("Set up your overlay", "Shown on your game screen when there's no second screen, and added to your recordings."),
            Step::Overlay => ("Set up the stats overlay", "Added to your recordings. It can also show on your game screen beside the dashboard."),
            Step::Controller => ("Show your controller?", "Draws your sticks, triggers and buttons as you press them. Skip this if you play with a mouse."),
            Step::Recording => ("Set up recording", "Uses your graphics card's video encoder. The overlays are added after the game closes."),
            Step::Shortcuts => ("Shortcuts and benchmarks", "These work while you play. Pick ones your games don't use."),
            Step::General => ("Startup, screens and anti-cheat", "When things appear, where, and when they stay out of the way."),
            _ => ("Ready to finish?", "Check your choices. Nothing is saved until you press Finish."),
        };
        let p = ui.painter().clone();
        text(&p, head, Align2::LEFT_CENTER, title, 26.0, TEXT);
        text(&p, head + vec2(0.0, 28.0), Align2::LEFT_CENTER, sub, 15.0, BODY);

        let foot = full.bottom() - 58.0;
        let body = Rect::from_min_max(pos2(full.left() + 28.0, full.top() + 122.0), pos2(full.right() - 28.0, foot - 10.0));
        let preview = matches!(step, Step::Overlay | Step::Controller);
        let left = if preview { Rect::from_min_max(body.min, pos2(body.left() + 500.0, body.bottom())) } else { body };
        let mut c = ui.new_child(egui::UiBuilder::new().max_rect(left).id_salt(("setup-page", self.step)));
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(&mut c, |ui| match step {
            Step::Overlay => self.page_overlay(ui),
            Step::Controller => self.page_controller(ui),
            Step::Recording => self.page_recording(ui),
            Step::Shortcuts => self.page_shortcuts(ui),
            Step::General => self.page_general(ui),
            _ => self.page_summary(ui),
        });
        if preview {
            // Show only this page's overlay, whether or not it is switched on for recordings.
            let mut s = self.s.clone();
            (s.rec_stats, s.rec_pad) = (step == Step::Overlay, step == Step::Controller);
            let mut c = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_max(pos2(left.right() + 24.0, body.top()), body.max)));
            c.set_clip_rect(Rect::from_min_max(pos2(left.right() + 24.0, body.top()), body.max));
            if step == Step::Controller {
                c.set_max_width(400.0); // leaves room for the whole pad below
            }
            video_preview(&mut c, &s, &mut self.preview_size, Some(step == Step::Overlay));
        }

        ui.painter().line_segment([pos2(full.left(), foot), pos2(full.right(), foot)], Stroke::new(1.0, EDGE));
        let last = step == Step::Summary;
        let slot = |i: f32| Rect::from_min_size(pos2(full.right() - 28.0 - 150.0 * (i + 1.0) - 10.0 * i, foot + 11.0), vec2(150.0, 36.0));
        if ui.put(slot(1.0), plain("Back")).clicked() {
            self.step -= 1;
        }
        if ui.put(slot(0.0), solid(if last { "Finish" } else { "Next" }, if last { GOOD } else { C_FPS })).clicked() {
            if last {
                self.s.setup_done = true;
                self.s.save();
                crate::autostart::set(self.s.watch);
                self.done = Some(self.s.view);
            } else {
                self.go(self.step + 1);
            }
        }
        // Everything has a sensible default, so the rest can be skipped.
        let skip = Rect::from_min_size(pos2(full.left() + 28.0, foot + 11.0), vec2(230.0, 36.0));
        if !last && ui.put(skip, plain("Keep the rest as it is")).clicked() {
            self.go(STEPS.len() - 1);
        }
    }

    fn go(&mut self, step: usize) {
        self.step = step;
        self.reached = self.reached.max(step);
    }

    /// The page names across the top: done, current, and still to come.
    fn steps(&mut self, ui: &mut egui::Ui, r: Rect) {
        let p = ui.painter().clone();
        p.rect_filled(r, CornerRadius::ZERO, PANEL);
        let w = (r.width() - 40.0) / STEPS.len() as f32;
        for (i, (_, name)) in STEPS.iter().enumerate() {
            let c = Rect::from_min_size(pos2(r.left() + 20.0 + i as f32 * w, r.top()), vec2(w, r.height()));
            let now = i == self.step;
            let open = i <= self.reached;
            let col = if now { C_FPS } else if open { TEXT } else { DIM };
            let dot = pos2(c.left() + 16.0, c.center().y);
            p.circle(dot, 11.0, if now { C_FPS } else { Color32::TRANSPARENT }, Stroke::new(1.5, col));
            text(&p, dot, Align2::CENTER_CENTER, i + 1, 13.0, if now { Color32::BLACK } else { col });
            text(&p, dot + vec2(19.0, 0.0), Align2::LEFT_CENTER, name, 15.0, col);
            if open && !now && ui.interact(c, ui.id().with(("setup-step", i)), egui::Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                self.step = i;
            }
        }
    }

    fn choose(&mut self, ui: &mut egui::Ui, full: Rect) {
        let p = ui.painter().clone();
        // Logo and name, centred as one line.
        let (side, y) = (44.0, full.top() + 78.0);
        let name = p.layout_no_wrap("Game Stat Monitor".into(), egui::FontId::proportional(24.0), TEXT);
        let x = full.center().x - (side + 12.0 + name.size().x) / 2.0;
        p.image(self.logo.id(), Rect::from_min_size(pos2(x, y - side / 2.0), vec2(side, side)), Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), Color32::WHITE);
        p.galley(pos2(x + side + 12.0, y - name.size().y / 2.0), name, TEXT);
        text(&p, pos2(full.center().x, full.top() + 126.0), Align2::CENTER_CENTER, "Where do you want your stats?", 26.0, TEXT);
        text(&p, pos2(full.center().x, full.top() + 154.0), Align2::CENTER_CENTER, "You can change this any time in Settings, on the General tab.", 15.0, BODY);
        let (m, gap) = (24.0, 20.0);
        let w = (full.width() - m * 2.0 - gap * 2.0) / 3.0;
        let top = full.top() + 176.0;
        let h = full.bottom() - top - 16.0;
        for (i, v) in [View::Overlay, View::Auto, View::Dashboard].into_iter().enumerate() {
            let r = Rect::from_min_size(pos2(full.left() + m + i as f32 * (w + gap), top), vec2(w, h));
            if self.card(ui, r, v) {
                // Keep "finished" for the Finish button; only the view changes here.
                let done = self.s.setup_done;
                self.s.choose(v);
                self.s.setup_done = done;
                self.go(1);
            }
        }
    }

    fn page_overlay(&mut self, ui: &mut egui::Ui) {
        let s = &mut self.s;
        ui.checkbox(&mut s.ov_enabled, "Show it live on my game screen");
        if s.view != View::Dashboard && !s.ov_enabled {
            ui.colored_label(WARN, "Off means no stats on screen until you press the shortcut.");
        }
        ui.checkbox(&mut s.rec_stats, "Add it to my recordings");
        ui.add_space(4.0);
        section(ui, "Stats to show");
        note(ui, "Tick what you want. Drag the handles to change the order.");
        ui.scope(|ui| stats_list(ui, s));
        ui.add_space(8.0);
        section(ui, "Look");
        ui.horizontal(|ui| {
            ui.label("Layout");
            ui.selectable_value(&mut s.ov_style, OverlayStyle::Bar, "One line");
            ui.selectable_value(&mut s.ov_style, OverlayStyle::Panel, "Panel");
        });
        anchor_picker(ui, "Position", &mut s.ov_anchor);
        ui.add(egui::Slider::new(&mut s.ov_scale, 0.5..=3.0).text("Size"));
        ui.add(egui::Slider::new(&mut s.ov_bg, 0.0..=1.0).text("Background"));
        ui.horizontal_wrapped(|ui| {
            ui.label("Theme");
            for t in &overlay::THEMES {
                // One piece each, so a colour never wraps away from its name.
                ui.allocate_ui_with_layout(vec2(98.0, 24.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.set_min_width(98.0);
                    swatch(ui, t.accent);
                    if ui.selectable_label(s.ov_theme == t.id, t.name).clicked() {
                        s.ov_theme = t.id.to_string();
                    }
                });
            }
        });
    }

    fn page_controller(&mut self, ui: &mut egui::Ui) {
        let s = &mut self.s;
        ui.checkbox(&mut s.pad_enabled, "Show it live on my game screen");
        ui.checkbox(&mut s.rec_pad, "Add it to my recordings");
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label("Buttons");
            ui.selectable_value(&mut s.pad_style, PadStyle::Xbox, "Xbox");
            ui.selectable_value(&mut s.pad_style, PadStyle::PlayStation, "PlayStation");
        });
        anchor_picker(ui, "Position", &mut s.pad_anchor);
        ui.add(egui::Slider::new(&mut s.pad_scale, 0.5..=3.0).text("Size"));
        ui.add(egui::Slider::new(&mut s.pad_opacity, 0.1..=1.0).text("Opacity"));
        ui.add(egui::Slider::new(&mut s.pad_bg, 0.0..=1.0).text("Background"));
        ui.horizontal(|ui| {
            ui.label("Hide when not used for");
            ui.add(egui::DragValue::new(&mut s.pad_autohide_s).range(0..=600).suffix(" s"));
            ui.label(RichText::new("0 = never hide").color(BODY));
        });
        note(ui, "PlayStation controllers need Steam Input or DS4Windows.");
    }

    fn page_recording(&mut self, ui: &mut egui::Ui) {
        if !self.detected.load(std::sync::atomic::Ordering::Acquire) {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Looking for video encoders…");
            });
            return;
        }
        if recorder::ffmpeg().is_none() {
            ui.colored_label(WARN, "Recording needs FFmpeg, which isn't installed.");
            ui.label("Install it with the command below, then run this setup again. Everything else works without it.");
            ui.code("winget install Gyan.FFmpeg");
            return;
        }
        let test = self.test.lock().unwrap().clone();
        section(ui, "Find the best settings for this PC");
        ui.horizontal(|ui| {
            let running = matches!(test, Test::Running);
            if ui.add_enabled(!running, solid("Run test", C_FPS).min_size(vec2(130.0, 32.0))).clicked() {
                self.start_test(ui.ctx());
            }
            match test {
                Test::Idle => ui.label(RichText::new("Tries your graphics card's encoders for a few seconds.").color(BODY)),
                Test::Running => {
                    ui.spinner();
                    ui.label("Testing…")
                }
                Test::Works(e, x) => ui.colored_label(GOOD, format!("{} works, {x:.0}× faster than needed for 1080p at 60 fps.", recorder::encoder_label(e))),
                Test::Failed => ui.colored_label(WARN, "No hardware encoder worked, so recording may not start on this PC."),
            }
        });
        if let Test::Works(e, _) = test {
            let best = if recorder::resolve_encoder("auto") == Some(e) { "auto" } else { e };
            if self.s.rec_encoder != best || self.s.rec_fps != 60 || self.s.rec_quality != 23 {
                if ui.add(plain("Use the recommended settings")).clicked() {
                    (self.s.rec_encoder, self.s.rec_fps, self.s.rec_quality) = (best.to_string(), 60, 23);
                }
            } else {
                ui.label(RichText::new("You're using the recommended settings.").color(BODY));
            }
        }
        ui.add_space(8.0);
        section(ui, "Video");
        let have = recorder::available_encoders();
        let s = &mut self.s;
        egui::Grid::new("setup-rec").num_columns(2).spacing([24.0, 12.0]).show(ui, |ui| {
            ui.label("Encoder");
            egui::ComboBox::from_id_salt("setup-enc").selected_text(recorder::encoder_label(&s.rec_encoder)).width(280.0).show_ui(ui, |ui| {
                for id in std::iter::once("auto").chain(have.iter().copied()) {
                    ui.selectable_value(&mut s.rec_encoder, id.to_string(), recorder::encoder_label(id));
                }
            });
            ui.end_row();
            ui.label("Frame rate");
            ui.horizontal(|ui| {
                for f in FPS_CHOICES {
                    ui.selectable_value(&mut s.rec_fps, f, format!("{f} fps"));
                }
            });
            ui.end_row();
            ui.label("Quality");
            ui.horizontal(|ui| {
                for (name, q) in QUALITY {
                    ui.selectable_value(&mut s.rec_quality, q, name);
                }
                if !QUALITY.iter().any(|(_, q)| *q == s.rec_quality) {
                    let _ = ui.selectable_label(true, format!("Custom ({})", s.rec_quality));
                }
            });
            ui.end_row();
        });
        ui.add_space(8.0);
        section(ui, "What to include");
        ui.checkbox(&mut s.rec_audio, "Game audio (everything you hear)");
        ui.checkbox(&mut s.rec_stats, "Stats overlay");
        ui.checkbox(&mut s.rec_pad, "Controller overlay");
        if s.view != View::Overlay {
            ui.checkbox(&mut s.rec_ask, "Ask me before each recording");
        }
    }

    fn start_test(&self, ctx: &egui::Context) {
        *self.test.lock().unwrap() = Test::Running;
        let (test, ctx) = (self.test.clone(), ctx.clone());
        std::thread::spawn(move || {
            let mut list = recorder::available_encoders();
            // The one that matches the GPU driving the screen goes first.
            if let Some(best) = recorder::resolve_encoder("auto") {
                list.retain(|e| *e != best);
                list.insert(0, best);
            }
            let found = list.into_iter().find_map(|e| recorder::test_encoder(e).filter(|x| *x >= 1.0).map(|x| Test::Works(e, x)));
            *test.lock().unwrap() = found.unwrap_or(Test::Failed);
            ctx.request_repaint();
        });
    }

    fn page_shortcuts(&mut self, ui: &mut egui::Ui) {
        let s = &mut self.s;
        let clash = clashes(s);
        section(ui, "Shortcuts");
        egui::Grid::new("setup-hk").num_columns(3).spacing([24.0, 12.0]).show(ui, |ui| {
            let rows: [(&str, &mut String); 4] = [
                ("Show or hide the stats overlay", &mut s.hk_overlay),
                ("Show or hide the controller", &mut s.hk_pad),
                ("Start or stop a benchmark", &mut s.hk_bench),
                ("Start or stop recording", &mut s.hk_record),
            ];
            for (i, (label, key)) in rows.into_iter().enumerate() {
                ui.label(label);
                egui::ComboBox::from_id_salt(("setup-hk", i)).selected_text(key.as_str()).width(170.0).show_ui(ui, |ui| {
                    for c in HOTKEY_CHOICES {
                        ui.selectable_value(key, c.to_string(), c);
                    }
                });
                if clash[i] {
                    ui.colored_label(WARN, "Used twice. Pick a different one.");
                }
                ui.end_row();
            }
        });
        ui.add_space(12.0);
        section(ui, "Benchmark length");
        ui.horizontal(|ui| {
            for secs in BENCH_CHOICES {
                let label = match secs {
                    0 => "Until I stop it".to_string(),
                    s if s >= 60 => format!("{} min", s / 60),
                    s => format!("{s} s"),
                };
                ui.selectable_value(&mut s.bench_seconds, secs, label);
            }
        });
        note(ui, "A benchmark records every frame, then shows your average and lowest FPS, stutters and temperatures.");
    }

    fn page_general(&mut self, ui: &mut egui::Ui) {
        let s = &mut self.s;
        section(ui, "Open by itself when a game starts?");
        ui.radio_value(&mut s.watch, true, "Yes, keep a small watcher running in the background (recommended)");
        ui.radio_value(&mut s.watch, false, "No, I'll open Game Stat Monitor myself before I play");
        note(ui, WATCHER_NOTE);
        ui.add_space(12.0);
        if s.view != View::Overlay {
            section(ui, "Dashboard screen");
            ui.radio_value(&mut s.dash_screen, "auto".to_string(), "Automatic (the first screen that isn't your main one)");
            for (i, m) in win::monitors().iter().enumerate().filter(|(_, m)| !m.primary) {
                ui.radio_value(&mut s.dash_screen, i.to_string(), format!("Screen {} ({}×{})", i + 1, m.rect.w(), m.rect.h()));
            }
            if !self.second {
                ui.colored_label(WARN, "No second screen is connected right now.");
            }
            ui.add_space(12.0);
        }
        section(ui, "Anti-cheat");
        ui.checkbox(&mut s.block_with_anticheat, "Hide the overlays in games with kernel anti-cheat (recommended)");
        note(ui, "Covers Vanguard, Easy Anti-Cheat, BattlEye, EA Javelin and others. Some of them, like Apex's, also block FPS readings.");
        note(ui, "If FPS is blocked, start MSI Afterburner with RTSS 7.3.6 or newer before the game. This app then reads FPS from it. Not every game allows RTSS.");
        ui.add_space(12.0);
        section(ui, "Screenshots and other recorders");
        ui.checkbox(&mut s.capture_visible, "Let screenshots, OBS and similar apps capture the overlays");
    }

    fn page_summary(&mut self, ui: &mut egui::Ui) {
        let mut go = None;
        egui::Grid::new("setup-sum").num_columns(3).spacing([28.0, 16.0]).show(ui, |ui| {
            for (step, name, val) in summary(&self.s) {
                ui.label(RichText::new(name).color(BODY));
                ui.label(RichText::new(val).size(16.0));
                if ui.link("Change").clicked() {
                    go = STEPS.iter().position(|(s, _)| *s == step);
                }
                ui.end_row();
            }
        });
        if clashes(&self.s).contains(&true) {
            ui.add_space(8.0);
            ui.colored_label(WARN, "Two shortcuts use the same keys, so only one of them will work.");
        }
        if let Some(i) = go {
            self.step = i;
        }
    }

    /// One big choice: picture, what it is, button.
    fn card(&self, ui: &mut egui::Ui, r: Rect, v: View) -> bool {
        let (accent, title, label) = match v {
            View::Overlay => (C_FPS, "On-screen overlay", "Use the overlay"),
            View::Auto => (GOOD, "Automatic", "Use automatic"),
            View::Dashboard => (C_MEM, "Second-screen dashboard", "Use the dashboard"),
        };
        let resp = ui.interact(r, egui::Id::new(("setup-card", label)), egui::Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        let hot = resp.hovered();
        let p = ui.painter().clone();
        p.rect(r, CornerRadius::same(12), PANEL, Stroke::new(if hot { 2.0 } else { 1.0 }, if hot { accent } else { EDGE }), StrokeKind::Inside);
        let img = Rect::from_min_size(r.min + vec2(10.0, 10.0), vec2(r.width() - 20.0, (r.width() - 20.0) * 9.0 / 16.0));
        self.view_picture(ui, img, v);

        let x = r.left() + 18.0;
        let mut y = img.bottom() + 26.0;
        text(&p, pos2(x, y), Align2::LEFT_CENTER, title, 21.0, TEXT);
        let lines: [(&str, Color32); 4] = match v {
            View::Overlay => [
                ("A slim bar of live stats on your game.", BODY),
                ("Works with one screen.", BODY),
                ("Your clicks go through to the game.", BODY),
                ("Hidden in kernel anti-cheat games.", BODY),
            ],
            View::Auto => [
                ("Second screen connected: the dashboard.", BODY),
                ("Only one screen: the overlay.", BODY),
                ("Switches when you plug in or unplug.", BODY),
                if self.second { ("Right now: the dashboard.", GOOD) } else { ("Right now: the overlay.", GOOD) },
            ],
            View::Dashboard => [
                ("Graphs, temperatures, latency and more.", BODY),
                ("Full screen, away from your game.", BODY),
                ("Keeps your game screen clean.", BODY),
                if self.second { ("Second screen found.", GOOD) } else { ("No second screen connected right now.", WARN) },
            ],
        };
        y += 32.0;
        for (s, c) in lines {
            text(&p, pos2(x, y), Align2::LEFT_CENTER, s, 15.0, c);
            y += 24.0;
        }
        let b = Rect::from_min_size(pos2(x, r.bottom() - 52.0), vec2(r.width() - 36.0, 36.0));
        if self.s.setup_done && self.s.view == v {
            // Not beside the title: the longest one leaves no room.
            text(&p, pos2(x, b.top() - 16.0), Align2::LEFT_CENTER, "In use now", 14.0, GOOD);
        }
        let btn = egui::Button::new(RichText::new(label).size(16.0).strong().color(Color32::BLACK)).fill(accent).corner_radius(CornerRadius::same(8));
        ui.put(b, btn).clicked() || resp.clicked()
    }

    fn view_picture(&self, ui: &mut egui::Ui, r: Rect, v: View) {
        match v {
            View::Overlay => {
                picture(ui.painter(), &self.overlay_img, r);
                self.sample_bar(ui, r, &[OvItem::Fps, OvItem::Gpu, OvItem::Cpu]);
            }
            View::Dashboard => {
                picture(ui.painter(), &self.dash_img, r);
                let at = |x: f32, y: f32| pos2(r.left() + r.width() * x, r.top() + r.height() * y);
                let small = r.width() < 400.0;
                let c = Rect::from_min_max(if small { at(0.18, 0.60) } else { at(0.40, 0.63) }, at(0.975, 0.965));
                close_up(&ui.painter().with_clip_rect(r), r, c, small);
            }
            View::Auto => {
                // The overlay's picture, with the dashboard's laid over it right of a slanted line.
                picture(ui.painter(), &self.overlay_img, r);
                let (top, bottom) = (0.62, 0.40);
                slice(ui.painter(), &self.dash_img, r, top, bottom);
                self.sample_bar(ui, r, &[OvItem::Fps, OvItem::Gpu]);
                let at = |x: f32, y: f32| pos2(r.left() + r.width() * x, r.top() + r.height() * y);
                fps_close_up(&ui.painter().with_clip_rect(r), Rect::from_min_max(at(0.68, 0.62), at(0.965, 0.95)));
            }
        }
    }

    /// The overlay as it looks in a game, with the chosen colours.
    fn sample_bar(&self, ui: &mut egui::Ui, r: Rect, items: &[OvItem]) {
        let s = Settings {
            ov_style: OverlayStyle::Bar,
            ov_items: items.to_vec(),
            ov_scale: if r.width() > 550.0 { 1.3 } else { 0.95 },
            ov_opacity: 1.0,
            ov_bg: 0.72,
            ov_bars: false,
            ov_theme: self.s.ov_theme.clone(),
            ov_accent: self.s.ov_accent,
            ..Default::default()
        };
        let at = Rect::from_min_max(r.min + vec2(8.0, 8.0), r.max);
        overlay::draw_stats(&mut ui.new_child(egui::UiBuilder::new().max_rect(at)), &s, &sample());
    }

    fn finished(&mut self, ui: &mut egui::Ui, full: Rect, v: View) {
        let overlay = v.resolve(self.second) == View::Overlay;
        let p = ui.painter().clone();
        let w = 620.0;
        let img = Rect::from_min_size(pos2(full.center().x - w / 2.0, full.top() + 26.0), vec2(w, w * 9.0 / 16.0));
        self.view_picture(ui, img, v);
        let cx = full.center().x;
        let y = img.bottom() + 42.0;
        text(&p, pos2(cx, y), Align2::CENTER_CENTER, "You're all set", 28.0, TEXT);
        let (a, b) = if !self.s.watch {
            ("Open Game Stat Monitor from the Start menu before you play.".to_string(), "To have it open by itself, turn that on in Settings, on the General tab.".to_string())
        } else if v == View::Auto {
            let now = if self.second { "the dashboard, on your second screen" } else { "the overlay, as only one screen is connected" };
            (format!("Start a game and your stats open by themselves. Right now that's {now}."), "It switches when you connect or unplug a second screen.".to_string())
        } else if overlay {
            ("Start a game and the overlay appears by itself.".to_string(), format!("Press {} to show or hide it.", self.s.hk_overlay))
        } else if self.second {
            ("Start a game and the dashboard opens on your second screen by itself.".to_string(), "It closes when you quit the game.".to_string())
        } else {
            ("Connect a second screen, then start a game: the dashboard opens there.".to_string(), "A tablet or phone used as a Windows display works too.".to_string())
        };
        text(&p, pos2(cx, y + 34.0), Align2::CENTER_CENTER, a, 16.0, BODY);
        text(&p, pos2(cx, y + 57.0), Align2::CENTER_CENTER, b, 16.0, BODY);
        let row = |i: f32| Rect::from_min_size(pos2(cx - 262.0 + i * 178.0, y + 84.0), vec2(168.0, 36.0));
        if ui.put(row(0.0), plain("Back")).clicked() {
            self.done = None;
        }
        if ui.put(row(1.0), plain("Open settings")).clicked() {
            if let Ok(exe) = std::env::current_exe() {
                let _ = std::process::Command::new(exe).args(["--settings", "overlay"]).spawn();
            }
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if ui.put(row(2.0), solid("Done", GOOD)).clicked() {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}

fn plain(s: &str) -> egui::Button<'static> {
    egui::Button::new(RichText::new(s).size(15.0).color(TEXT)).fill(PANEL).stroke(Stroke::new(1.0, EDGE)).corner_radius(CornerRadius::same(8))
}

fn solid(s: &str, c: Color32) -> egui::Button<'static> {
    egui::Button::new(RichText::new(s).size(15.0).strong().color(Color32::BLACK)).fill(c).corner_radius(CornerRadius::same(8))
}

fn section(ui: &mut egui::Ui, s: &str) {
    ui.label(RichText::new(s).size(17.0).strong());
}

fn note(ui: &mut egui::Ui, s: &str) {
    ui.label(RichText::new(s).size(14.0).color(BODY));
}

/// Which of the four shortcuts share their keys with another one.
fn clashes(s: &Settings) -> [bool; 4] {
    let k = [&s.hk_overlay, &s.hk_pad, &s.hk_bench, &s.hk_record].map(|k| crate::hotkeys::parse(k));
    std::array::from_fn(|i| k[i].is_some() && (0..4).any(|j| j != i && k[j] == k[i]))
}

fn summary(s: &Settings) -> Vec<(Step, &'static str, String)> {
    let shown = |live: bool, rec: bool| match (live, rec) {
        (true, true) => "on your game screen and in recordings",
        (true, false) => "on your game screen",
        (false, true) => "in recordings only",
        (false, false) => "off",
    };
    let quality = QUALITY.iter().find(|q| q.1 == s.rec_quality).map(|q| q.0.to_string()).unwrap_or_else(|| format!("Quality {}", s.rec_quality));
    let bench = if s.bench_seconds == 0 { "until you stop it".to_string() } else { format!("{} seconds", s.bench_seconds) };
    vec![
        (Step::View, "Stats view", s.view.label().into()),
        (Step::Overlay, "Stats overlay", format!("{}, {}", s.ov_anchor.label(), shown(s.ov_enabled, s.rec_stats))),
        (Step::Controller, "Controller", format!("{}, {}", s.pad_anchor.label(), shown(s.pad_enabled, s.rec_pad))),
        (Step::Recording, "Recording", format!("{}, {} fps, {}", recorder::encoder_label(&s.rec_encoder), s.rec_fps, quality)),
        (Step::Shortcuts, "Overlay shortcut", s.hk_overlay.clone()),
        (Step::Shortcuts, "Record shortcut", s.hk_record.clone()),
        (Step::Shortcuts, "Benchmark", format!("{}, runs {bench}", s.hk_bench)),
        (Step::General, "Opens by itself", if s.watch { "Yes, when a game starts" } else { "No" }.into()),
        (Step::General, "Kernel anti-cheat games", if s.block_with_anticheat { "Overlays stay hidden" } else { "Overlays are allowed" }.into()),
    ]
}

/// Example numbers for the overlay picture: the same as in the dashboard photo, so neither view
/// looks as if it costs performance.
fn sample() -> Stats {
    Stats { fps: Some(86.0), gpu_ok: true, gpu_load: 37.0, gpu_temp: 77.0, cpu_load: 29.0, cpu_temp: Some(83.0), vram: 6.8, vram_total: 8.0, ..Default::default() }
}

/// The part of a picture right of a slanted line; `top` and `bottom` are where the line meets
/// the picture's edges, as fractions of its width.
fn slice(p: &egui::Painter, t: &TextureHandle, r: Rect, top: f32, bottom: f32) {
    // Inset by the picture's border; the right-hand corners are cut to match its rounding.
    let (r, k) = (r.shrink(1.0), 5.0);
    let (a, b) = (pos2(r.left() + r.width() * top, r.top()), pos2(r.left() + r.width() * bottom, r.bottom()));
    let pts = [a, pos2(r.right() - k, r.top()), pos2(r.right(), r.top() + k), pos2(r.right(), r.bottom() - k), pos2(r.right() - k, r.bottom()), b];
    let mut m = egui::Mesh::with_texture(t.id());
    for q in pts {
        m.vertices.push(egui::epaint::Vertex { pos: q, uv: pos2((q.x - r.left()) / r.width(), (q.y - r.top()) / r.height()), color: Color32::WHITE });
    }
    for i in 1..pts.len() as u32 - 1 {
        m.add_triangle(0, i, i + 1);
    }
    p.add(m);
    p.line_segment([a, b], Stroke::new(3.0, TEXT));
}

/// The dashboard's main numbers, enlarged from the laptop in the photo.
fn close_up(p: &egui::Painter, r: Rect, c: Rect, small: bool) {
    let at = |x: f32, y: f32| pos2(r.left() + r.width() * x, r.top() + r.height() * y);
    // Lines from the laptop's screen to the close-up.
    let line = Stroke::new(1.0, C_MEM.gamma_multiply(0.6));
    p.line_segment([at(0.624, 0.58), c.left_top() + vec2(8.0, 0.0)], line);
    p.line_segment([at(0.868, 0.595), c.right_top() - vec2(8.0, 0.0)], line);
    panel(p, c);
    let (label, big, name_size, value) = if small { (12.0, 38.0, 13.0, 14.0) } else { (13.0, 50.0, 15.0, 17.0) };
    let i = c.shrink2(if small { vec2(10.0, 6.0) } else { vec2(12.0, 12.0) });
    text(p, i.left_top(), Align2::LEFT_TOP, "FPS", label, BODY);
    mono(p, pos2(i.left(), i.bottom() + 5.0), Align2::LEFT_BOTTOM, "86", big, C_FPS);
    let step = i.height() / 3.0;
    for (n, (name, val, col)) in [("GPU", "37%  77°C", C_GPU), ("CPU", "29%  83°C", C_CPU), ("VRAM", "6.8 GB", C_MEM)].into_iter().enumerate() {
        let y = i.top() + step * (n as f32 + 0.5);
        text(p, pos2(i.left() + i.width() * 0.36, y), Align2::LEFT_CENTER, name, name_size, col);
        mono(p, pos2(i.right(), y), Align2::RIGHT_CENTER, val, value, TEXT);
    }
}

fn fps_close_up(p: &egui::Painter, c: Rect) {
    panel(p, c);
    text(p, pos2(c.center().x, c.top() + c.height() * 0.2), Align2::CENTER_CENTER, "FPS", c.height() * 0.2, BODY);
    mono(p, pos2(c.center().x, c.top() + c.height() * 0.62), Align2::CENTER_CENTER, "86", c.height() * 0.62, C_FPS);
}

fn panel(p: &egui::Painter, c: Rect) {
    p.rect(c, CornerRadius::same(8), Color32::from_rgba_unmultiplied(8, 10, 13, 245), Stroke::new(1.5, C_MEM), StrokeKind::Inside);
}

fn picture(p: &egui::Painter, t: &TextureHandle, r: Rect) {
    let uv = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
    p.add(egui::epaint::RectShape::filled(r, CornerRadius::same(8), Color32::WHITE).with_texture(t.id(), uv));
    p.rect_stroke(r, CornerRadius::same(8), Stroke::new(1.0, EDGE), StrokeKind::Inside);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_shortcuts_are_flagged() {
        let mut s = Settings::default();
        assert_eq!(clashes(&s), [false; 4]);
        s.hk_record = "shift+ctrl+F9".into(); // same keys as the overlay's, written differently
        assert_eq!(clashes(&s), [true, false, false, true]);
    }

    #[test]
    fn summary_reflects_choices() {
        let mut s = Settings::default();
        s.choose(View::Overlay);
        s.rec_quality = 21;
        let t: Vec<String> = summary(&s).into_iter().map(|r| r.2).collect();
        assert_eq!(t[0], "On-screen overlay");
        assert!(t[1].ends_with("on your game screen and in recordings"));
        assert!(t[3].ends_with("Quality 21"));
    }

    #[test]
    fn bundled_images_decode() {
        for png in [&include_bytes!("../../assets/overlay.png")[..], &include_bytes!("../../assets/dashboard.png")[..]] {
            let d = eframe::icon_data::from_png_bytes(png).expect("valid PNG");
            assert_eq!((d.width * 9) / 16, d.height);
        }
    }
}
