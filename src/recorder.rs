//! Gameplay recording through FFmpeg, kept on the GPU: Desktop Duplication captures the game's
//! screen (with the overlay windows on it, as you see them), and the GPU's own video encoder
//! (NVENC, AMF or Quick Sync) compresses it. The CPU only moves game audio.
//!
//! Desktop Duplication is the screen capture Windows offers every app; nothing touches the game.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::audio::Loopback;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Vendor {
    Nvidia,
    Amd,
    Intel,
    Other,
}

/// Encoders offered in the settings: (id, label, vendor). "auto" picks by the capture GPU.
pub const ENCODERS: [(&str, &str, Vendor); 9] = [
    ("hevc_nvenc", "NVIDIA NVENC · HEVC", Vendor::Nvidia),
    ("h264_nvenc", "NVIDIA NVENC · H.264", Vendor::Nvidia),
    ("av1_nvenc", "NVIDIA NVENC · AV1", Vendor::Nvidia),
    ("hevc_amf", "AMD AMF · HEVC", Vendor::Amd),
    ("h264_amf", "AMD AMF · H.264", Vendor::Amd),
    ("av1_amf", "AMD AMF · AV1", Vendor::Amd),
    ("hevc_qsv", "Intel Quick Sync · HEVC", Vendor::Intel),
    ("h264_qsv", "Intel Quick Sync · H.264", Vendor::Intel),
    ("av1_qsv", "Intel Quick Sync · AV1", Vendor::Intel),
];

pub fn encoder_label(id: &str) -> &'static str {
    if id == "auto" {
        return "Auto (match the GPU)";
    }
    ENCODERS.iter().find(|e| e.0 == id).map(|e| e.1).unwrap_or("Unknown encoder")
}

fn vendor_of(id: &str) -> Vendor {
    ENCODERS.iter().find(|e| e.0 == id).map(|e| e.2).unwrap_or(Vendor::Other)
}

/// The GPU driving the primary display, which is the one Desktop Duplication captures from.
pub fn capture_vendor() -> Vendor {
    use windows_sys::Win32::Graphics::Gdi::{EnumDisplayDevicesW, DISPLAY_DEVICEW};
    const PRIMARY: u32 = 0x4;
    for i in 0..16 {
        let mut d: DISPLAY_DEVICEW = unsafe { std::mem::zeroed() };
        d.cb = std::mem::size_of::<DISPLAY_DEVICEW>() as u32;
        if unsafe { EnumDisplayDevicesW(std::ptr::null(), i, &mut d, 0) } == 0 {
            break;
        }
        if d.StateFlags & PRIMARY != 0 {
            let n = String::from_utf16_lossy(&d.DeviceString).to_lowercase();
            return if n.contains("nvidia") {
                Vendor::Nvidia
            } else if n.contains("amd") || n.contains("radeon") {
                Vendor::Amd
            } else if n.contains("intel") {
                Vendor::Intel
            } else {
                Vendor::Other
            };
        }
    }
    Vendor::Other
}

/// Find FFmpeg: next to the exe, on PATH, or where winget, Scoop or Chocolatey put it.
pub fn ffmpeg() -> Option<PathBuf> {
    static FOUND: OnceLock<Option<PathBuf>> = OnceLock::new();
    FOUND
        .get_or_init(|| {
            let exe_dir = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf));
            let mut c: Vec<PathBuf> = exe_dir.into_iter().map(|d| d.join("ffmpeg.exe")).collect();
            if let Some(path) = std::env::var_os("PATH") {
                c.extend(std::env::split_paths(&path).map(|d| d.join("ffmpeg.exe")));
            }
            if let Some(local) = std::env::var_os("LOCALAPPDATA") {
                let pk = PathBuf::from(local).join(r"Microsoft\WinGet\Packages");
                if let Ok(rd) = std::fs::read_dir(&pk) {
                    for e in rd.flatten().filter(|e| e.file_name().to_string_lossy().to_lowercase().contains("ffmpeg")) {
                        if let Ok(inner) = std::fs::read_dir(e.path()) {
                            c.extend(inner.flatten().map(|d| d.path().join(r"bin\ffmpeg.exe")));
                        }
                    }
                }
            }
            if let Some(home) = std::env::var_os("USERPROFILE") {
                c.push(PathBuf::from(home).join(r"scoop\shims\ffmpeg.exe"));
            }
            c.push(PathBuf::from(r"C:\ProgramData\chocolatey\bin\ffmpeg.exe"));
            c.into_iter().find(|p| p.is_file())
        })
        .clone()
}

/// Hardware encoders this FFmpeg build has (checked once).
pub fn available_encoders() -> Vec<&'static str> {
    static LIST: OnceLock<Vec<&'static str>> = OnceLock::new();
    LIST.get_or_init(|| {
        let Some(ff) = ffmpeg() else { return Vec::new() };
        let out = Command::new(ff)
            .args(["-hide_banner", "-encoders"])
            .creation_flags_no_window()
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
            .unwrap_or_default();
        ENCODERS.iter().map(|e| e.0).filter(|id| out.contains(&format!(" {id} "))).collect()
    })
    .clone()
}

trait NoWindow {
    fn creation_flags_no_window(&mut self) -> &mut Self;
}
impl NoWindow for Command {
    fn creation_flags_no_window(&mut self) -> &mut Self {
        use std::os::windows::process::CommandExt;
        // No console window, below-normal priority.
        self.creation_flags(0x0800_0000 | 0x0000_4000)
    }
}

/// Pick the encoder: the setting, or for "auto" the first one made by the capture GPU's vendor.
pub fn resolve_encoder(setting: &str) -> Option<&'static str> {
    let have = available_encoders();
    if setting != "auto" {
        return have.iter().copied().find(|e| *e == setting);
    }
    let v = capture_vendor();
    have.iter().copied().find(|e| vendor_of(e) == v).or_else(|| have.first().copied())
}

/// Encode two seconds of a 1080p60 test pattern and return how many times faster than real time
/// it ran, or `None` if this encoder does not work here (listed by FFmpeg, but no such GPU).
pub fn test_encoder(encoder: &str) -> Option<f32> {
    let start = Instant::now();
    let ok = Command::new(ffmpeg()?)
        .args(["-hide_banner", "-v", "error", "-f", "lavfi", "-i", "testsrc2=size=1920x1080:rate=60", "-t", "2", "-vf", "format=nv12"])
        .args(encoder_args(encoder, 60, 23))
        .args(["-f", "null", "-"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags_no_window()
        .status()
        .is_ok_and(|s| s.success());
    ok.then(|| 2.0 / start.elapsed().as_secs_f32().max(0.01))
}

/// True when this encoder is on another GPU than the screen, so frames go through system memory.
pub fn crosses_gpus(encoder: &str) -> bool {
    vendor_of(encoder) != capture_vendor()
}

pub struct Options {
    pub encoder: &'static str,
    pub fps: u32,
    /// Constant-quality level: lower is better and bigger (about 18 to 30).
    pub quality: u32,
    pub audio: bool,
    /// Area to record, relative to the captured screen: (x, y, w, h). None = the whole screen.
    pub region: Option<(i32, i32, i32, i32)>,
    pub path: PathBuf,
}

pub struct Recorder {
    child: Child,
    stdin: Option<ChildStdin>,
    audio: Option<Loopback>,
    errors: Arc<Mutex<String>>,
    /// When the first video frame was captured, estimated from FFmpeg's progress reports.
    video_start: Arc<Mutex<Option<Instant>>>,
    pub path: PathBuf,
    pub start: Instant,
    pub encoder: &'static str,
}

fn video_args(o: &Options) -> (String, Vec<String>) {
    let mut grab = format!("ddagrab=output_idx=0:framerate={}:draw_mouse=0", o.fps);
    if let Some((x, y, w, h)) = o.region {
        grab += &format!(":offset_x={}:offset_y={}:video_size={}x{}", x.max(0), y.max(0), w & !1, h & !1);
    }
    let same_gpu = !crosses_gpus(o.encoder);
    let chain = match vendor_of(o.encoder) {
        // Quick Sync takes its own surfaces: map the captured texture across on the GPU.
        Vendor::Intel if same_gpu => format!("{grab},hwmap=derive_device=qsv,format=qsv"),
        _ if same_gpu => grab,
        // Encoder on another GPU: bring frames to system memory (heavier, but works).
        _ => format!("{grab},hwdownload,format=bgra"),
    };
    (chain, encoder_args(o.encoder, o.fps, o.quality))
}

/// Constant-quality settings for each vendor's encoder.
pub fn encoder_args(encoder: &str, fps: u32, quality: u32) -> Vec<String> {
    let q = quality.clamp(10, 40).to_string();
    let gop = (fps * 2).to_string();
    match vendor_of(encoder) {
        Vendor::Nvidia => vec!["-preset", "p4", "-tune", "hq", "-rc", "vbr", "-cq", &q, "-b:v", "0", "-g", &gop],
        Vendor::Amd => vec!["-quality", "balanced", "-rc", "cqp", "-qp_i", &q, "-qp_p", &q, "-g", &gop],
        Vendor::Intel => vec!["-preset", "medium", "-global_quality", &q, "-g", &gop],
        Vendor::Other => vec![],
    }
    .into_iter()
    .map(String::from)
    .collect()
}

/// Read FFmpeg's `-progress` reports; each says how much video is out, which dates the first
/// frame. The earliest estimate is the best (reports only arrive late, never early).
pub fn watch_progress(out: std::process::ChildStdout, start: Arc<Mutex<Option<Instant>>>, done_us: Option<Arc<std::sync::atomic::AtomicU64>>) {
    std::thread::spawn(move || {
        use std::io::BufRead;
        for line in std::io::BufReader::new(out).lines().map_while(Result::ok) {
            let Some(v) = line.strip_prefix("out_time_us=") else { continue };
            let Ok(us) = v.trim().parse::<i64>() else { continue };
            if us <= 0 {
                continue;
            }
            if let Some(d) = &done_us {
                d.store(us as u64, std::sync::atomic::Ordering::Relaxed);
            }
            if let Some(t) = Instant::now().checked_sub(Duration::from_micros(us as u64)) {
                let mut s = start.lock().unwrap();
                if s.is_none_or(|old| t < old) {
                    *s = Some(t);
                }
            }
        }
    });
}

impl Recorder {
    pub fn start(o: Options) -> Result<Recorder, String> {
        let ff = ffmpeg().ok_or("FFmpeg was not found. Install it (for example `winget install Gyan.FFmpeg`) and try again.")?;
        if let Some(dir) = o.path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
        }
        let audio = if o.audio { Loopback::start().ok() } else { None };
        let (chain, enc) = video_args(&o);
        let mut cmd = Command::new(ff);
        cmd.args(["-hide_banner", "-loglevel", "error", "-y"]);
        if let Some(a) = &audio {
            cmd.args(["-f", a.format.sample_fmt, "-ar"])
                .arg(a.format.rate.to_string())
                .arg("-ac")
                .arg(a.format.channels.to_string())
                .arg("-i")
                .arg(&a.pipe);
        }
        cmd.arg("-filter_complex").arg(format!("{chain}[v]")).args(["-map", "[v]"]);
        if audio.is_some() {
            cmd.args(["-map", "0:a", "-c:a", "aac", "-b:a", "192k"]);
        }
        cmd.args(["-c:v", o.encoder]).args(&enc);
        // Fragmented MP4: the file stays playable even if recording is cut off.
        cmd.args(["-movflags", "+frag_keyframe+empty_moov+default_base_moof", "-progress", "pipe:1", "-stats_period", "0.25"]).arg(&o.path);
        cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).creation_flags_no_window();
        let mut child = cmd.spawn().map_err(|e| format!("could not start FFmpeg: {e}"))?;
        crate::win::tie_child_to_us(&child);
        let errors = Arc::new(Mutex::new(String::new()));
        if let Some(mut err) = child.stderr.take() {
            let sink = errors.clone();
            std::thread::spawn(move || {
                let mut buf = [0u8; 1024];
                while let Ok(n) = err.read(&mut buf) {
                    if n == 0 {
                        break;
                    }
                    let mut s = sink.lock().unwrap();
                    s.push_str(&String::from_utf8_lossy(&buf[..n]));
                    if s.len() > 4000 {
                        let cut = s.len() - 4000;
                        s.drain(..cut);
                    }
                }
            });
        }
        let stdin = child.stdin.take();
        let video_start = Arc::new(Mutex::new(None));
        if let Some(out) = child.stdout.take() {
            watch_progress(out, video_start.clone(), None);
        }
        let mut r = Recorder { child, stdin, audio, errors, video_start, path: o.path, start: Instant::now(), encoder: o.encoder };
        // A bad encoder or capture setting fails within a moment; report it instead of a dead file.
        std::thread::sleep(Duration::from_millis(700));
        if let Ok(Some(_)) = r.child.try_wait() {
            let msg = r.errors.lock().unwrap().trim().to_string();
            r.finish();
            return Err(if msg.is_empty() { "FFmpeg stopped right away".into() } else { msg });
        }
        Ok(r)
    }

    pub fn video_start(&self) -> Option<Instant> {
        *self.video_start.lock().unwrap()
    }

    /// Stop and wait (up to 10 s) for the file to be finished. For shutdown.
    pub fn stop_and_wait(mut self) -> PathBuf {
        if let Some(mut s) = self.stdin.take() {
            let _ = s.write_all(b"q");
        }
        self.finish();
        self.path.clone()
    }

    pub fn running(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    pub fn last_error(&self) -> String {
        self.errors.lock().unwrap().trim().to_string()
    }

    /// Ask FFmpeg to finish the file ("q"), then wait for it on a background thread.
    pub fn stop(mut self) -> PathBuf {
        if let Some(mut s) = self.stdin.take() {
            let _ = s.write_all(b"q");
        }
        let path = self.path.clone();
        std::thread::spawn(move || self.finish());
        path
    }

    fn finish(&mut self) {
        let t = Instant::now();
        while matches!(self.child.try_wait(), Ok(None)) && t.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(100));
        }
        let _ = self.child.kill();
        if let Some(a) = self.audio.take() {
            a.stop();
        }
    }
}

/// Finished videos: `Videos\Game Stat Monitor`.
pub fn videos_dir() -> PathBuf {
    std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_default().join(r"Videos\Game Stat Monitor")
}

/// Clean recordings waiting for (or kept after) the overlay export: `...\Raw`.
pub fn raw_dir() -> PathBuf {
    videos_dir().join("Raw")
}

/// `Videos\Game Stat Monitor\<game> <stamp>.mp4`
pub fn output_path(game: &str, stamp: &str) -> PathBuf {
    let safe: String = game.chars().map(|c| if c.is_alphanumeric() || c == ' ' || c == '-' { c } else { '_' }).collect();
    videos_dir().join(format!("{} {stamp}.mp4", safe.trim()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nvenc_args_stay_on_gpu() {
        let o = Options { encoder: "hevc_nvenc", fps: 60, quality: 23, audio: false, region: None, path: "x.mp4".into() };
        let (chain, enc) = video_args(&o);
        if capture_vendor() == Vendor::Nvidia {
            assert_eq!(chain, "ddagrab=output_idx=0:framerate=60:draw_mouse=0");
        }
        assert!(enc.windows(2).any(|w| w[0] == "-cq" && w[1] == "23"));
    }

    #[test]
    fn region_is_even() {
        let o = Options { encoder: "h264_nvenc", fps: 30, quality: 20, audio: false, region: Some((8, 31, 1601, 901)), path: "x.mp4".into() };
        let (chain, _) = video_args(&o);
        assert!(chain.contains(":offset_x=8:offset_y=31:video_size=1600x900"), "{chain}");
    }

    /// Records 3 s of the main screen with game audio and checks the file. Captures the real
    /// screen, so it only runs when asked: `cargo test -- --ignored records_three_seconds`.
    #[test]
    #[ignore]
    fn records_three_seconds() {
        let enc = resolve_encoder("auto").expect("a hardware encoder");
        let path = std::env::temp_dir().join("gsm-record-test.mp4");
        let r = Recorder::start(Options { encoder: enc, fps: 60, quality: 23, audio: true, region: Some((0, 0, 1280, 720)), path: path.clone() })
            .expect("recording starts");
        assert!(r.audio.is_some(), "loopback audio opened");
        let spawned = Instant::now();
        std::thread::sleep(Duration::from_secs(3));
        let start = r.video_start().expect("first frame dated from FFmpeg progress");
        let lead = spawned.saturating_duration_since(start).as_secs_f64() + start.saturating_duration_since(spawned).as_secs_f64();
        println!("first frame {lead:.3} s from the start call returning");
        assert!(lead < 2.0);
        let mut r = r;
        if let Some(mut s) = r.stdin.take() {
            let _ = s.write_all(b"q");
        }
        r.finish();
        let probe = ffmpeg().unwrap().with_file_name("ffprobe.exe");
        let out = Command::new(probe)
            .args(["-v", "error", "-show_entries", "stream=codec_type,codec_name,width,height:format=duration", "-of", "compact"])
            .arg(&path)
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout).to_string();
        println!("{enc}: {text}");
        let _ = std::fs::remove_file(&path);
        assert!(text.contains("codec_type=video") && text.contains("width=1280"), "{text}");
        assert!(text.contains("codec_type=audio"), "{text}");
        let dur: f32 = text.split("duration=").nth(1).and_then(|d| d.trim().parse().ok()).unwrap_or(0.0);
        assert!(dur > 2.0, "{text}");
    }

    #[test]
    fn output_name_is_safe() {
        let p = output_path("Cyberpunk 2077: Phantom/Liberty", "2026-12-22 01-53");
        assert!(p.ends_with("Cyberpunk 2077_ Phantom_Liberty 2026-12-22 01-53.mp4"), "{p:?}");
    }
}
