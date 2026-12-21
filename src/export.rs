//! The overlay export: after the game session, draws the stats and controller overlays into a
//! clean recording, using the timeline logged while recording and the current overlay settings.
//!
//! Runs as its own process (`--export <raw.mp4>`) at idle priority, so it outlives the
//! dashboard and never competes with a game: it waits until no game is running, pauses if one
//! starts, and encodes with the GPU's video encoder.

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::controller::Pad;
use crate::overlay::{self, Stats};
use crate::recorder;
use crate::settings::Settings;
use crate::telemetry::{self, Timeline};
use crate::vrender::Renderer;
use crate::win::{self, Pipe};

const NO_WINDOW: u32 = 0x0800_0000;
const IDLE_PRIORITY: u32 = 0x0000_0040;

/// `<raw>.status.txt`: one line the dashboard shows next to the recording.
pub fn status_path(raw: &Path) -> PathBuf {
    raw.with_extension("status.txt")
}

pub fn read_status(raw: &Path) -> Option<String> {
    std::fs::read_to_string(status_path(raw)).ok().map(|s| s.trim().to_string())
}

fn set_status(raw: &Path, s: &str) {
    let _ = std::fs::write(status_path(raw), s);
}

/// The finished video's path for a raw recording: beside the `Raw` folder it sits in.
pub fn final_path(raw: &Path) -> PathBuf {
    let dir = raw.parent().filter(|p| p.file_name().is_some_and(|n| n.eq_ignore_ascii_case("Raw"))).and_then(Path::parent);
    dir.map(Path::to_path_buf).unwrap_or_else(recorder::videos_dir).join(raw.file_name().unwrap_or_default())
}

/// Start the exporter for a raw recording as a separate background process.
pub fn spawn(raw: &Path) {
    set_status(raw, "Waiting for the game to close");
    if let Ok(exe) = std::env::current_exe() {
        let _ = Command::new(exe).arg("--export").arg(raw).creation_flags(NO_WINDOW | IDLE_PRIORITY).spawn();
    }
}

/// A game or the dashboard (which only runs alongside a game) is up.
fn game_running() -> bool {
    win::mutex_exists("Local\\GameStatMonitorWindow") || crate::game::detect(crate::sources::read_rtss().as_deref()).is_some()
}

/// Seconds of video, from ffprobe.
fn duration(video: &Path) -> Option<f64> {
    let probe = recorder::ffmpeg()?.with_file_name("ffprobe.exe");
    let out = Command::new(probe)
        .args(["-v", "error", "-show_entries", "format=duration", "-of", "default=nw=1:nk=1"])
        .arg(video)
        .creation_flags(NO_WINDOW)
        .output()
        .ok()?;
    String::from_utf8_lossy(&out.stdout).trim().parse().ok()
}

/// One overlay drawn into the video: a fixed-size image placed at (x, y).
struct Layer {
    w: usize,
    h: usize,
    fps: u32,
    x: i32,
    y: i32,
    pipe_name: String,
    pipe: Pipe,
    kind: Kind,
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Stats,
    Pad,
}

/// The widest the stats overlay can get in this recording, so its image size never changes.
fn widest_stats(tl: &Timeline) -> Stats {
    let longest_fg = tl.all_stats().filter_map(|s| s.fg.clone()).max_by_key(|f| f.0.chars().count());
    Stats {
        fps: Some(888.0),
        low1: Some(888.0),
        low01: Some(888.0),
        frametime: Some(88.8),
        fg: longest_fg.map(|(n, _)| (n, 888.0)),
        gpu_ok: true,
        gpu_load: 100.0,
        gpu_temp: 100.0,
        cpu_load: 100.0,
        cpu_temp: Some(100.0),
        latency: Some(888.8),
        clock: "88:88".into(),
        graph: vec![8.0; 60],
        ..Default::default()
    }
}

/// Exporter process entry point.
pub fn run(raw: PathBuf) {
    win::low_impact(true);
    let started = Instant::now();
    // One export at a time; the rest wait their turn.
    while !win::try_lock("Local\\GameStatMonitorExport") {
        std::thread::sleep(Duration::from_secs(5));
        if started.elapsed() > Duration::from_secs(48 * 3600) {
            return;
        }
    }
    match export(&raw) {
        Ok(out) => set_status(&raw, &format!("Done: {}", out.display())),
        Err(e) => set_status(&raw, &format!("Failed: {e}")),
    }
}

fn wait_for_no_game(raw: &Path, what: &str) {
    let mut said = false;
    while game_running() {
        if !said {
            set_status(raw, what);
            said = true;
        }
        std::thread::sleep(Duration::from_secs(5));
    }
}

fn export(raw: &Path) -> Result<PathBuf, String> {
    wait_for_no_game(raw, "Waiting for the game to close");
    let tl = Timeline::load(&telemetry::path_for(raw)).ok_or("the recording's timeline is missing")?;
    let s = Settings::load();
    let ff = recorder::ffmpeg().ok_or("FFmpeg not found")?;
    let encoder = recorder::resolve_encoder(&s.rec_encoder).ok_or("no hardware video encoder available")?;
    let secs = duration(raw).ok_or("could not read the recording (is it complete?)")?;
    let out = final_path(raw);
    let part = out.with_extension("exporting.mp4");

    // Overlay size follows the video: settings are in points at 1080p.
    let k = tl.height as f32 / 1080.0;
    let video = win::Rect { left: 0, top: 0, right: tl.width, bottom: tl.height };
    let dpi = (96.0 * k).round() as u32;
    let mut renderer = Renderer::new();
    let mut layers: Vec<Layer> = Vec::new();
    let tag = std::process::id();
    if s.rec_stats {
        let wide = widest_stats(&tl);
        let size = renderer.measure(&mut |ui| overlay::draw_stats(ui, &s, &wide));
        let (w, h) = (((size.x + 6.0) * k).ceil() as usize, ((size.y + 2.0) * k).ceil() as usize);
        let (x, y) = overlay::position(&video, dpi, w as i32, h as i32, s.ov_anchor, s.ov_dx, s.ov_dy);
        let name = format!(r"\\.\pipe\gsm-export-stats-{tag}");
        let pipe = Pipe::create(&name, (w * h * 4) as u32).ok_or("could not create a pipe")?;
        layers.push(Layer { w, h, fps: 10, x, y, pipe_name: name, pipe, kind: Kind::Stats });
    }
    if s.rec_pad && tl.has_pad() {
        let size = overlay::PAD_SIZE * s.pad_scale;
        let (w, h) = ((size.x * k).ceil() as usize, (size.y * k).ceil() as usize);
        let (x, y) = overlay::position(&video, dpi, w as i32, h as i32, s.pad_anchor, s.pad_dx, s.pad_dy);
        let name = format!(r"\\.\pipe\gsm-export-pad-{tag}");
        let pipe = Pipe::create(&name, (w * h * 4) as u32).ok_or("could not create a pipe")?;
        layers.push(Layer { w, h, fps: tl.fps.clamp(10, 120), x, y, pipe_name: name, pipe, kind: Kind::Pad });
    }
    if layers.is_empty() {
        // Nothing to draw: the clean recording is the video.
        std::fs::rename(raw, &out).or_else(|_| std::fs::copy(raw, &out).map(|_| ())).map_err(|e| e.to_string())?;
        return Ok(out);
    }

    let mut cmd = Command::new(ff);
    cmd.args(["-hide_banner", "-loglevel", "error", "-y", "-hwaccel", "auto", "-i"]).arg(raw);
    for l in &layers {
        cmd.args(["-f", "rawvideo", "-pix_fmt", "rgba", "-s", &format!("{}x{}", l.w, l.h), "-framerate", &l.fps.to_string(), "-i", &l.pipe_name]);
    }
    let mut graph = String::from("[0:v]format=yuv420p[b0]");
    for (i, l) in layers.iter().enumerate() {
        graph += &format!(";[b{i}][{}:v]overlay=x={}:y={}:alpha=premultiplied:eof_action=repeat:shortest=1[b{}]", i + 1, l.x, l.y, i + 1);
    }
    cmd.arg("-filter_complex").arg(graph).args(["-map", &format!("[b{}]", layers.len()), "-map", "0:a?", "-c:a", "copy", "-c:v", encoder]);
    cmd.args(recorder::encoder_args(encoder, tl.fps, s.rec_quality));
    cmd.args(["-movflags", "+faststart", "-progress", "pipe:1", "-stats_period", "1"]).arg(&part);
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).creation_flags(NO_WINDOW | IDLE_PRIORITY);
    let mut child = cmd.spawn().map_err(|e| format!("could not start FFmpeg: {e}"))?;
    win::tie_child_to_us(&child);
    let done_us = Arc::new(AtomicU64::new(0));
    if let Some(o) = child.stdout.take() {
        recorder::watch_progress(o, Arc::new(Mutex::new(None)), Some(done_us.clone()));
    }
    let errors = Arc::new(Mutex::new(String::new()));
    if let Some(mut e) = child.stderr.take() {
        let sink = errors.clone();
        std::thread::spawn(move || {
            use std::io::Read;
            let mut s = String::new();
            let _ = e.read_to_string(&mut s);
            *sink.lock().unwrap() = s;
        });
    }

    // Feed each overlay from its own thread; a game starting pauses everything.
    let paused = Arc::new(AtomicBool::new(false));
    let tl = Arc::new(tl);
    let mut threads = Vec::new();
    for l in layers {
        let (tl, s, paused) = (tl.clone(), s.clone(), paused.clone());
        threads.push(std::thread::spawn(move || feed(l, &tl, &s, secs, &paused)));
    }
    loop {
        if let Ok(Some(_)) = child.try_wait() {
            break;
        }
        let game = game_running();
        if game != paused.load(Ordering::Relaxed) {
            paused.store(game, Ordering::Relaxed);
        }
        let pct = (done_us.load(Ordering::Relaxed) as f64 / 1e6 / secs * 100.0).clamp(0.0, 100.0);
        set_status(raw, &if game { format!("Paused while a game runs ({pct:.0}%)") } else { format!("Adding overlays: {pct:.0}%") });
        std::thread::sleep(Duration::from_secs(2));
    }
    for t in threads {
        let _ = t.join();
    }
    let ok = child.wait().map(|s| s.success()).unwrap_or(false);
    if !ok || !part.is_file() {
        let _ = std::fs::remove_file(&part);
        let e = errors.lock().unwrap().trim().to_string();
        return Err(if e.is_empty() { "FFmpeg failed".into() } else { e.lines().last().unwrap_or("").to_string() });
    }
    let _ = std::fs::remove_file(&out);
    std::fs::rename(&part, &out).map_err(|e| e.to_string())?;
    Ok(out)
}

/// Write one overlay's frames for the whole video. Frames are re-drawn only when what they
/// show changes; otherwise the last image is sent again.
fn feed(l: Layer, tl: &Timeline, s: &Settings, secs: f64, paused: &AtomicBool) {
    win::background_thread();
    l.pipe.connect();
    let mut r = Renderer::new();
    let k = tl.height as f32 / 1080.0;
    let frames = (secs * l.fps as f64).ceil() as usize + 2;
    let mut last_key: Option<(usize, bool)> = None;
    let mut img: Vec<u8> = vec![0; l.w * l.h * 4];
    let frac = s.ov_anchor.frac();
    for i in 0..frames {
        while paused.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(500));
        }
        let t = i as f64 / l.fps as f64;
        match l.kind {
            Kind::Stats => {
                let cur = tl.stats_at(t);
                let key = (cur.map(|c| c.0).unwrap_or(usize::MAX), false);
                if last_key != Some(key) {
                    last_key = Some(key);
                    img = match cur {
                        Some((_, st)) => r.render(l.w, l.h, k, frac, &mut |ui| overlay::draw_stats(ui, s, st)),
                        None => vec![0; l.w * l.h * 4],
                    };
                }
            }
            Kind::Pad => {
                let (pad, key): (Pad, (usize, bool)) = tl.pad_at(t, s.pad_autohide_s);
                if last_key != Some(key) {
                    last_key = Some(key);
                    img = if key.1 {
                        vec![0; l.w * l.h * 4]
                    } else {
                        r.render(l.w, l.h, k, (0.0, 0.0), &mut |ui| {
                            overlay::draw_pad(ui, s, &pad, false);
                            overlay::PAD_SIZE * s.pad_scale
                        })
                    };
                }
            }
        }
        if !l.pipe.write(&img) {
            return; // FFmpeg has all it needs
        }
    }
}
