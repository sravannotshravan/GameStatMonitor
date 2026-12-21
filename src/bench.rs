//! Benchmark runs: every PresentMon frame plus sensor readings between start and stop, summed
//! up into the usual numbers and saved next to the exe in `benchmarks\`:
//! one CSV of frames per run, and one line per run in `summary.csv` for comparisons.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use crate::sources::{self, Frame};

/// One sensor reading, taken every 250 ms during a run.
#[derive(Clone, Copy, Debug, Default)]
pub struct Sample {
    pub gpu_load: f32,
    pub gpu_temp: f32,
    pub gpu_power: f32,
    pub gpu_clock: f32,
    pub vram: f32,
    pub cpu_load: f32,
    pub cpu_temp: Option<f32>,
}

pub struct Running {
    pub start: Instant,
    pub game: String,
    pub when: (String, String),
    pub limit: Option<Duration>,
    pub samples: Vec<Sample>,
}

impl Running {
    pub fn new(game: &str, seconds: u32) -> Self {
        Running {
            start: Instant::now(),
            game: game.to_string(),
            when: stamp(),
            limit: (seconds > 0).then(|| Duration::from_secs(seconds as u64)),
            samples: Vec::new(),
        }
    }
    pub fn done(&self) -> bool {
        self.limit.is_some_and(|l| self.start.elapsed() >= l)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Summary {
    pub when: String,
    pub game: String,
    pub seconds: f32,
    pub frames: usize,
    pub avg_fps: f32,
    pub low1: f32,
    pub low01: f32,
    pub median_ms: f32,
    pub p99_ms: f32,
    pub max_ms: f32,
    /// Frames that took over 2.5x the median (and at least 8 ms more): visible hitches.
    pub stutters: usize,
    pub base_fps: Option<f32>,
    pub multiplier: Option<f32>,
    pub gpu_load: f32,
    pub gpu_temp_max: f32,
    pub gpu_power: f32,
    pub gpu_clock: f32,
    pub vram_max: f32,
    pub cpu_load: f32,
    pub cpu_temp_max: Option<f32>,
    pub latency_ms: Option<f32>,
    pub file: String,
}

/// Local time as ("20261222-0153", "22 Dec 01:53").
pub fn stamp() -> (String, String) {
    let mut t: windows_sys::Win32::Foundation::SYSTEMTIME = unsafe { std::mem::zeroed() };
    unsafe { windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut t) };
    const MON: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    (
        format!("{:04}{:02}{:02}-{:02}{:02}{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond),
        format!("{} {} {:02}:{:02}", t.wDay, MON[(t.wMonth.clamp(1, 12) - 1) as usize], t.wHour, t.wMinute),
    )
}

/// Average fps of the slowest `pct` of frames ("1% low").
fn low(sorted_desc: &[f32], pct: f32) -> f32 {
    let n = ((sorted_desc.len() as f32 * pct).ceil() as usize).clamp(1, sorted_desc.len());
    1000.0 / (sorted_desc[..n].iter().sum::<f32>() / n as f32).max(0.001)
}

pub fn summarize(run: &Running, frames: &[Frame]) -> Option<Summary> {
    let ft: Vec<f32> = frames.iter().map(|f| f.frametime).filter(|v| *v > 0.0).collect();
    if ft.len() < 10 {
        return None;
    }
    let total_ms: f32 = ft.iter().sum();
    let mut desc = ft.clone();
    desc.sort_by(|a, b| b.partial_cmp(a).unwrap());
    let asc: Vec<f32> = desc.iter().rev().copied().collect();
    let pick = |q: f32| asc[((asc.len() - 1) as f32 * q) as usize];
    let median = pick(0.5);
    let stutters = ft.iter().filter(|v| **v > median * 2.5 && **v > median + 8.0).count();
    let refs: Vec<&Frame> = frames.iter().collect();
    let fg = sources::split_frames(&refs);
    let lat: Vec<f32> = frames.iter().filter_map(|f| f.latency).collect();
    let s = &run.samples;
    let avg = |f: fn(&Sample) -> f32| if s.is_empty() { 0.0 } else { s.iter().map(f).sum::<f32>() / s.len() as f32 };
    let max = |f: fn(&Sample) -> f32| s.iter().map(f).fold(0.0, f32::max);
    Some(Summary {
        when: run.when.1.clone(),
        game: run.game.replace([',', '\n', '\r'], " "),
        seconds: total_ms / 1000.0,
        frames: ft.len(),
        avg_fps: ft.len() as f32 * 1000.0 / total_ms,
        low1: low(&desc, 0.01),
        low01: low(&desc, 0.001),
        median_ms: median,
        p99_ms: pick(0.99),
        max_ms: desc[0],
        stutters,
        base_fps: fg.map(|g| g.base),
        multiplier: fg.map(|g| g.multiplier),
        gpu_load: avg(|x| x.gpu_load),
        gpu_temp_max: max(|x| x.gpu_temp),
        gpu_power: avg(|x| x.gpu_power),
        gpu_clock: avg(|x| x.gpu_clock),
        vram_max: max(|x| x.vram),
        cpu_load: avg(|x| x.cpu_load),
        cpu_temp_max: s.iter().filter_map(|x| x.cpu_temp).reduce(f32::max),
        latency_ms: (!lat.is_empty()).then(|| lat.iter().sum::<f32>() / lat.len() as f32),
        file: String::new(),
    })
}

pub fn dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("benchmarks")))
        .unwrap_or_else(|| PathBuf::from("benchmarks"))
}

const HEADER: &str = "when,game,seconds,frames,avg_fps,low1,low01,median_ms,p99_ms,max_ms,stutters,base_fps,multiplier,gpu_load,gpu_temp_max,gpu_power,gpu_clock,vram_max,cpu_load,cpu_temp_max,latency_ms,file";

fn opt(v: Option<f32>) -> String {
    v.map(|v| format!("{v:.2}")).unwrap_or_default()
}

impl Summary {
    fn to_line(&self) -> String {
        format!(
            "{},{},{:.1},{},{:.1},{:.1},{:.1},{:.2},{:.2},{:.1},{},{},{},{:.0},{:.0},{:.0},{:.0},{:.2},{:.0},{},{},{}",
            self.when, self.game, self.seconds, self.frames, self.avg_fps, self.low1, self.low01, self.median_ms, self.p99_ms,
            self.max_ms, self.stutters, opt(self.base_fps), opt(self.multiplier), self.gpu_load, self.gpu_temp_max,
            self.gpu_power, self.gpu_clock, self.vram_max, self.cpu_load, opt(self.cpu_temp_max), opt(self.latency_ms), self.file
        )
    }
    fn from_line(l: &str) -> Option<Summary> {
        let v: Vec<&str> = l.split(',').collect();
        if v.len() < 22 {
            return None;
        }
        let f = |i: usize| v[i].parse::<f32>().unwrap_or(0.0);
        let o = |i: usize| v[i].parse::<f32>().ok();
        Some(Summary {
            when: v[0].into(),
            game: v[1].into(),
            seconds: f(2),
            frames: v[3].parse().unwrap_or(0),
            avg_fps: f(4),
            low1: f(5),
            low01: f(6),
            median_ms: f(7),
            p99_ms: f(8),
            max_ms: f(9),
            stutters: v[10].parse().unwrap_or(0),
            base_fps: o(11),
            multiplier: o(12),
            gpu_load: f(13),
            gpu_temp_max: f(14),
            gpu_power: f(15),
            gpu_clock: f(16),
            vram_max: f(17),
            cpu_load: f(18),
            cpu_temp_max: o(19),
            latency_ms: o(20),
            file: v[21].into(),
        })
    }
}

/// Write the run's frames and add its summary line. Runs on a background thread.
pub fn save(mut sum: Summary, frames: Vec<Frame>, file_stamp: String) {
    std::thread::spawn(move || {
        let d = dir();
        if std::fs::create_dir_all(&d).is_err() {
            return;
        }
        let safe: String = sum.game.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
        let name = format!("{safe}-{file_stamp}.csv");
        let t0 = frames.first().map(|f| f.at);
        let mut csv = String::with_capacity(frames.len() * 48 + 128);
        csv += "t_ms,frametime_ms,displayed_ms,gpu_busy_ms,cpu_busy_ms,latency_ms,frame_type\n";
        let o = |v: Option<f32>| v.map(|v| format!("{v:.3}")).unwrap_or_default();
        for f in &frames {
            let t = t0.map(|t| (f.at - t).as_secs_f64() * 1000.0).unwrap_or(0.0);
            csv += &format!(
                "{t:.1},{:.3},{},{},{},{},{}\n",
                f.frametime,
                o(f.displayed),
                o(f.gpu_busy),
                o(f.cpu_busy),
                o(f.latency),
                f.frame_type.as_deref().unwrap_or("")
            );
        }
        let _ = std::fs::write(d.join(&name), csv);
        sum.file = name;
        let path = d.join("summary.csv");
        let mut all = std::fs::read_to_string(&path).unwrap_or_default();
        if !all.starts_with("when,") {
            all = format!("{HEADER}\n");
        }
        all += &sum.to_line();
        all.push('\n');
        let _ = std::fs::write(path, all);
    });
}

/// Earlier runs of this game, newest first.
pub fn history(game: &str) -> Vec<Summary> {
    let game = game.replace([',', '\n', '\r'], " ");
    let text = std::fs::read_to_string(dir().join("summary.csv")).unwrap_or_default();
    let mut v: Vec<Summary> = text.lines().skip(1).filter_map(Summary::from_line).filter(|s| s.game == game).collect();
    v.reverse();
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frames(ft: &[f32], repeats: usize) -> Vec<Frame> {
        let now = Instant::now();
        (0..repeats)
            .flat_map(|_| ft.iter().copied())
            .map(|v| Frame { at: now, frametime: v, displayed: None, gpu_busy: Some(v * 0.8), cpu_busy: None, latency: Some(20.0), frame_type: None })
            .collect()
    }

    #[test]
    fn summary_numbers() {
        // 99 frames at 10 ms and one 50 ms hitch, 10 times over.
        let mut ft = vec![10.0; 99];
        ft.push(50.0);
        let run = Running::new("Test, Game", 0);
        let s = summarize(&run, &frames(&ft, 10)).unwrap();
        assert_eq!(s.frames, 1000);
        assert!((s.avg_fps - 1000.0 / 10.4).abs() < 0.1, "{s:?}");
        assert!((s.low1 - 20.0).abs() < 0.01, "{s:?}"); // worst 1% = the ten 50 ms frames
        assert_eq!(s.stutters, 10);
        assert_eq!(s.median_ms, 10.0);
        assert_eq!(s.game, "Test  Game");
        assert_eq!(s.latency_ms, Some(20.0));
        assert!(s.multiplier.is_none());
    }

    #[test]
    fn line_round_trip() {
        let run = Running::new("Game", 60);
        let mut s = summarize(&run, &frames(&[16.0, 17.0, 15.0], 20)).unwrap();
        s.file = "Game-x.csv".into();
        let back = Summary::from_line(&s.to_line()).unwrap();
        assert_eq!(back.frames, s.frames);
        assert_eq!(back.file, "Game-x.csv");
        assert!((back.avg_fps - s.avg_fps).abs() < 0.05);
    }
}
