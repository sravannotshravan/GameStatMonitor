//! The timeline saved next to a raw recording: overlay stats 4 times a second and every
//! controller change. The exporter replays it to draw the overlays into the video afterwards.
//!
//! Plain tab-separated text, written as it happens, so a crash still leaves a usable file:
//! `M` meta, `S` stats, `P` controller, `T` the video's start time on the log's clock.

use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::controller::Pad;
use crate::overlay::{Shared, Stats};

/// `Raw\Game 2026-12-22 01-53.mp4` -> `Raw\Game 2026-12-22 01-53.gsm.tsv`
pub fn path_for(video: &Path) -> PathBuf {
    video.with_extension("gsm.tsv")
}

fn o(v: Option<f32>) -> String {
    v.map(|v| format!("{v:.2}")).unwrap_or_default()
}

fn stats_line(t: f64, s: &Stats) -> String {
    let (fg_name, fg_base) = s.fg.clone().map(|(n, b)| (n.replace('\t', " "), format!("{b:.1}"))).unwrap_or_default();
    let graph: Vec<String> = s.graph.iter().map(|v| format!("{v:.1}")).collect();
    format!(
        "S\t{t:.3}\t{}\t{}\t{}\t{}\t{fg_name}\t{fg_base}\t{}\t{:.0}\t{:.0}\t{:.0}\t{:.0}\t{:.2}\t{:.2}\t{:.0}\t{}\t{:.2}\t{:.2}\t{}\t{}\t{}\t{}\n",
        o(s.fps),
        o(s.low1),
        o(s.low01),
        o(s.frametime),
        s.gpu_ok as u8,
        s.gpu_load,
        s.gpu_temp,
        s.gpu_power,
        s.gpu_clock,
        s.vram,
        s.vram_total,
        s.cpu_load,
        o(s.cpu_temp),
        s.ram,
        s.ram_total,
        o(s.latency),
        s.clock,
        graph.join(","),
        s.gpu_name.replace('\t', " ")
    )
}

fn parse_stats(f: &[&str]) -> Option<(f64, Stats)> {
    // S, t, fps, 1%, 0.1%, frame time, fg name, fg base, gpu ok, gpu load, gpu temp, power,
    // clock, vram, vram total, cpu, cpu temp, ram, ram total, latency, time of day, graph, GPU name (newer files)
    if f.len() < 22 {
        return None;
    }
    let n = |i: usize| f[i].parse::<f32>().ok();
    let z = |i: usize| n(i).unwrap_or(0.0);
    let fg = (!f[6].is_empty()).then(|| (f[6].to_string(), z(7)));
    Some((
        f[1].parse().ok()?,
        Stats {
            fps: n(2),
            low1: n(3),
            low01: n(4),
            frametime: n(5),
            fg,
            gpu_ok: f[8] == "1",
            gpu_load: z(9),
            gpu_temp: z(10),
            gpu_power: z(11),
            gpu_clock: z(12),
            vram: z(13),
            vram_total: z(14),
            cpu_load: z(15),
            cpu_temp: n(16),
            ram: z(17),
            ram_total: z(18),
            latency: n(19),
            clock: f[20].to_string(),
            gpu_name: f.get(22).map(|s| s.to_string()).unwrap_or_default(),
            graph: f[21].split(',').filter_map(|v| v.parse().ok()).collect(),
            ..Default::default()
        },
    ))
}

fn pad_line(t: f64, p: &Pad) -> String {
    format!("P\t{t:.3}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n", p.connected as u8, p.buttons, p.lt, p.rt, p.lx, p.ly, p.rx, p.ry)
}

fn same_pad(a: &Pad, b: &Pad) -> bool {
    (a.connected, a.buttons, a.lt, a.rt, a.lx, a.ly, a.rx, a.ry) == (b.connected, b.buttons, b.lt, b.rt, b.lx, b.ly, b.rx, b.ry)
}

/// Writes the timeline while a recording runs.
pub struct Logger {
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
    start: Instant,
    path: PathBuf,
}

impl Logger {
    /// `size` and `fps` describe the video. Stats are taken from `shared` (which the dashboard
    /// refreshes 4 times a second) and the controller from `pad` when given.
    pub fn start(path: PathBuf, size: (i32, i32), fps: u32, game: &str, shared: Arc<Mutex<Shared>>, pad: Option<Arc<Mutex<Pad>>>) -> std::io::Result<Logger> {
        let file = std::fs::File::create(&path)?;
        let mut w = BufWriter::new(file);
        writeln!(w, "#gsm-timeline 1")?;
        writeln!(w, "M\t{}\t{}\t{}\t{}", size.0, size.1, fps, game.replace(['\t', '\n'], " "))?;
        w.flush()?;
        let stop = Arc::new(AtomicBool::new(false));
        let start = Instant::now();
        let st = stop.clone();
        let thread = std::thread::spawn(move || {
            crate::win::background_thread();
            let mut last_pad: Option<Pad> = None;
            let mut last_stats = Instant::now() - Duration::from_secs(1);
            let mut last_flush = Instant::now();
            while !st.load(Ordering::Relaxed) {
                let t = start.elapsed().as_secs_f64();
                if let Some(pad) = &pad {
                    let p = *pad.lock().unwrap();
                    if last_pad.is_none_or(|l| !same_pad(&l, &p)) {
                        let _ = w.write_all(pad_line(t, &p).as_bytes());
                        last_pad = Some(p);
                    }
                }
                if last_stats.elapsed() >= Duration::from_millis(250) {
                    last_stats = Instant::now();
                    let s = shared.lock().unwrap().stats.clone();
                    let _ = w.write_all(stats_line(t, &s).as_bytes());
                }
                if last_flush.elapsed() >= Duration::from_secs(2) {
                    last_flush = Instant::now();
                    let _ = w.flush();
                }
                std::thread::sleep(Duration::from_millis(8));
            }
            let _ = w.flush();
        });
        Ok(Logger { stop, thread: Some(thread), start, path })
    }

    /// Finish the file. `video_start` is when the video's first frame was captured.
    pub fn finish(mut self, video_start: Option<Instant>) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        // Log time of the video's first frame; negative when the video started first.
        let offset = video_start
            .map(|v| if v >= self.start { (v - self.start).as_secs_f64() } else { -(self.start - v).as_secs_f64() })
            .unwrap_or(0.0);
        if let Ok(mut f) = std::fs::OpenOptions::new().append(true).open(&self.path) {
            let _ = writeln!(f, "T\t{offset:.3}");
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct PadAt {
    t: f64,
    pad: Pad,
    /// Last moment (log time) with input, if any so far.
    last_input: Option<f64>,
}

pub struct Timeline {
    pub width: i32,
    pub height: i32,
    pub fps: u32,
    pub game: String,
    /// Log time at which the video starts.
    pub offset: f64,
    stats: Vec<(f64, Stats)>,
    pads: Vec<PadAt>,
}

impl Timeline {
    pub fn load(path: &Path) -> Option<Timeline> {
        Self::parse(&std::fs::read_to_string(path).ok()?)
    }

    pub fn parse(text: &str) -> Option<Timeline> {
        let mut tl = Timeline { width: 0, height: 0, fps: 60, game: String::new(), offset: 0.0, stats: Vec::new(), pads: Vec::new() };
        let mut last_input: Option<f64> = None;
        let mut prev_active = false;
        for line in text.lines() {
            let f: Vec<&str> = line.split('\t').collect();
            match f[0] {
                "M" if f.len() >= 5 => {
                    tl.width = f[1].parse().unwrap_or(0);
                    tl.height = f[2].parse().unwrap_or(0);
                    tl.fps = f[3].parse().unwrap_or(60);
                    tl.game = f[4].to_string();
                }
                "S" => tl.stats.extend(parse_stats(&f)),
                "P" if f.len() >= 10 => {
                    let Ok(t) = f[1].parse::<f64>() else { continue };
                    let n = |i: usize| f[i].parse::<i32>().unwrap_or(0);
                    let pad = Pad {
                        connected: f[2] == "1",
                        slot: 0,
                        buttons: n(3) as u16,
                        lt: n(4) as u8,
                        rt: n(5) as u8,
                        lx: n(6) as i16,
                        ly: n(7) as i16,
                        rx: n(8) as i16,
                        ry: n(9) as i16,
                        last_input: None,
                    };
                    // Input held until now counts as input up to now.
                    if prev_active || pad.active() {
                        last_input = Some(t);
                    }
                    prev_active = pad.active();
                    tl.pads.push(PadAt { t, pad, last_input });
                }
                "T" if f.len() >= 2 => tl.offset = f[1].parse().unwrap_or(0.0),
                _ => {}
            }
        }
        (tl.width > 0 && tl.height > 0).then_some(tl)
    }

    pub fn all_stats(&self) -> impl Iterator<Item = &Stats> {
        self.stats.iter().map(|s| &s.1)
    }

    pub fn has_pad(&self) -> bool {
        self.pads.iter().any(|p| p.pad.connected)
    }

    /// Stats shown at `video_t` seconds into the video.
    pub fn stats_at(&self, video_t: f64) -> Option<(usize, &Stats)> {
        let t = video_t + self.offset;
        let i = self.stats.partition_point(|s| s.0 <= t);
        i.checked_sub(1).map(|i| (i, &self.stats[i].1))
    }

    /// Controller state at `video_t`, with `last_input` set so auto-hide works as it did live.
    /// Also returns a key that changes whenever the drawing would.
    pub fn pad_at(&self, video_t: f64, autohide_s: u32) -> (Pad, (usize, bool)) {
        let t = video_t + self.offset;
        let i = self.pads.partition_point(|p| p.t <= t);
        let Some(e) = i.checked_sub(1).map(|i| self.pads[i]) else { return (Pad::default(), (usize::MAX, false)) };
        let mut pad = e.pad;
        let since = if pad.active() { Some(0.0) } else { e.last_input.map(|li| (t - li).max(0.0)) };
        pad.last_input = since.and_then(|s| Instant::now().checked_sub(Duration::from_secs_f64(s)));
        let hidden = autohide_s > 0 && since.is_none_or(|s| s >= autohide_s as f64);
        (pad, (i, hidden))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timeline_round_trip() {
        let s = Stats { fps: Some(143.6), low1: Some(98.0), fg: Some(("DLSS MFG ×4".into(), 36.0)), gpu_ok: true, gpu_name: "RTX 4060".into(), gpu_load: 64.0, cpu_temp: Some(78.0), clock: "02:11".into(), graph: vec![6.9, 7.1, 15.0], ..Default::default() };
        let pressed = Pad { connected: true, buttons: crate::controller::A, ..Default::default() };
        let idle = Pad { connected: true, ..Default::default() };
        let text = format!(
            "#gsm-timeline 1\nM\t1920\t1080\t60\tCyberpunk 2077\n{}{}{}{}T\t0.500\n",
            pad_line(0.2, &idle),
            stats_line(0.3, &s),
            pad_line(1.0, &pressed),
            pad_line(1.5, &idle)
        );
        let tl = Timeline::parse(&text).unwrap();
        assert_eq!((tl.width, tl.height, tl.fps, tl.game.as_str()), (1920, 1080, 60, "Cyberpunk 2077"));
        assert_eq!(tl.offset, 0.5);
        // Video time 0 = log time 0.5: the stats sample at 0.3 applies.
        let (_, st) = tl.stats_at(0.0).unwrap();
        assert_eq!(st.fps, Some(143.6));
        assert_eq!(st.fg.as_ref().unwrap().0, "DLSS MFG ×4");
        assert_eq!((st.graph.clone(), st.gpu_name.as_str()), (vec![6.9, 7.1, 15.0], "RTX 4060"));
        assert!(tl.stats_at(-0.4).is_none());
        // A pressed at log 1.0 (video 0.5), released at log 1.5 (video 1.0).
        assert!(tl.pad_at(0.6, 0).0.down(crate::controller::A));
        assert!(!tl.pad_at(1.2, 0).0.down(crate::controller::A));
        // Auto-hide after 2 s without input: shown at video 2.5 (1.5 s idle), hidden at 3.5.
        assert!(!tl.pad_at(2.5, 2).1 .1);
        assert!(tl.pad_at(3.5, 2).1 .1);
    }
}
