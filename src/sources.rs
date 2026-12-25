//! Data sources: NVML (GPU), RTSS shared memory (FPS + API), MSI Afterburner shared memory
//! (CPU temperature and more), and PresentMon (per-frame timing, latency, frame type).

use std::collections::VecDeque;
use std::io::{BufRead, BufReader};
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::AtomicU32;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::CloseHandle;
use windows_sys::Win32::System::Memory::*;

use crate::win::wide;

// ---------------------------------------------------------------- GPU (NVML)

#[derive(Clone, Default)]
pub struct GpuSample {
    /// Full sensor readings (NVML). Without them only the game's load and VRAM are known.
    pub ok: bool,
    /// The game was measured to run on this GPU; otherwise it is just the first one found.
    pub in_use: bool,
    pub name: String,
    pub util: f32,
    pub mem_ctrl: f32,
    pub temp: f32,
    pub vram_used_gb: f32,
    pub vram_total_gb: f32,
    pub clock_mhz: f32,
    pub mem_clock_mhz: f32,
    pub power_w: f32,
    pub power_limit_w: f32,
    pub fan_pct: Option<f32>,
    pub pstate: String,
    pub limits: String,
}

/// Reads the GPU the process in `pid` runs on (0 = no game yet).
pub fn spawn_gpu_poller(pid: Arc<AtomicU32>) -> Arc<Mutex<GpuSample>> {
    let shared = Arc::new(Mutex::new(GpuSample::default()));
    let out = shared.clone();
    let active = crate::gpus::spawn_watch(pid);
    std::thread::spawn(move || {
        crate::win::background_thread();
        use nvml_wrapper::Nvml;
        use nvml_wrapper::enum_wrappers::device::{Clock, TemperatureSensor};
        let nvml = Nvml::init().ok();
        let devs: Vec<_> = nvml
            .iter()
            .flat_map(|n| (0..n.device_count().unwrap_or(0)).filter_map(|i| n.device_by_index(i).ok()))
            .map(|d| (d.name().unwrap_or_else(|_| "NVIDIA GPU".into()), d))
            .collect();
        let first = if devs.is_empty() { crate::gpus::adapters().first().map(|a| a.name.clone()) } else { None };
        loop {
            let on = active.lock().unwrap().clone();
            // The game's own card; before a game is measured, the first one.
            let found = match &on {
                Some(u) => devs.iter().find(|(n, _)| *n == u.name),
                None => devs.first(),
            };
            let Some((name, dev)) = found else {
                *out.lock().unwrap() = match on {
                    Some(u) => GpuSample { in_use: true, name: u.name, util: u.load, vram_used_gb: u.vram_gb, vram_total_gb: u.vram_total_gb, ..Default::default() },
                    None => GpuSample { name: first.clone().unwrap_or_default(), ..Default::default() },
                };
                std::thread::sleep(Duration::from_millis(500));
                continue;
            };
            let mut s = GpuSample { ok: true, in_use: on.is_some(), name: name.clone(), ..Default::default() };
            if let Ok(u) = dev.utilization_rates() {
                s.util = u.gpu as f32;
                s.mem_ctrl = u.memory as f32;
            }
            s.temp = dev.temperature(TemperatureSensor::Gpu).unwrap_or(0) as f32;
            if let Ok(m) = dev.memory_info() {
                s.vram_used_gb = m.used as f32 / 1073741824.0;
                s.vram_total_gb = m.total as f32 / 1073741824.0;
            }
            s.clock_mhz = dev.clock_info(Clock::Graphics).unwrap_or(0) as f32;
            s.mem_clock_mhz = dev.clock_info(Clock::Memory).unwrap_or(0) as f32;
            s.power_w = dev.power_usage().unwrap_or(0) as f32 / 1000.0;
            s.power_limit_w = dev.enforced_power_limit().unwrap_or(0) as f32 / 1000.0;
            s.fan_pct = dev.fan_speed(0).ok().map(|f| f as f32);
            s.pstate = dev.performance_state().map(|p| pstate_name(&format!("{p:?}"))).unwrap_or_default();
            s.limits = throttle_text(dev);
            *out.lock().unwrap() = s;
            std::thread::sleep(Duration::from_millis(500));
        }
    });
    shared
}

fn pstate_name(debug: &str) -> String {
    let words = ["Zero", "One", "Two", "Three", "Four", "Five", "Six", "Seven", "Eight", "Nine", "Ten", "Eleven", "Twelve", "Thirteen", "Fourteen", "Fifteen"];
    words.iter().position(|w| *w == debug).map(|i| format!("P{i}")).unwrap_or_else(|| debug.to_string())
}

fn throttle_text(dev: &nvml_wrapper::Device) -> String {
    let Ok(r) = dev.current_throttle_reasons() else { return String::new() };
    let raw = r.bits();
    // NVML clocks-event bits.
    let names = [
        (0x2, "App clocks"),
        (0x4, "Power cap"),
        (0x8, "HW slowdown"),
        (0x20, "SW thermal"),
        (0x40, "HW thermal"),
        (0x80, "Power brake"),
        (0x100, "Display clocks"),
    ];
    let v: Vec<&str> = names.iter().filter(|(b, _)| raw & b != 0).map(|(_, n)| *n).collect();
    if v.is_empty() {
        if raw & 0x1 != 0 { "Idle".into() } else { "None".into() }
    } else {
        v.join(", ")
    }
}

// ---------------------------------------------------------------- shared memory helpers

struct Mapping {
    handle: *mut std::ffi::c_void,
    view: MEMORY_MAPPED_VIEW_ADDRESS,
}

impl Mapping {
    fn open(name: &str) -> Option<Self> {
        unsafe {
            let n = wide(name);
            let h = OpenFileMappingW(FILE_MAP_READ, 0, n.as_ptr());
            if h.is_null() {
                return None;
            }
            let v = MapViewOfFile(h, FILE_MAP_READ, 0, 0, 0);
            if v.Value.is_null() {
                CloseHandle(h);
                return None;
            }
            Some(Mapping { handle: h, view: v })
        }
    }
    fn size(&self) -> usize {
        unsafe {
            let mut mbi: MEMORY_BASIC_INFORMATION = std::mem::zeroed();
            VirtualQuery(self.view.Value, &mut mbi, std::mem::size_of::<MEMORY_BASIC_INFORMATION>());
            mbi.RegionSize
        }
    }
    fn bytes(&self) -> &[u8] {
        unsafe { std::slice::from_raw_parts(self.view.Value as *const u8, self.size()) }
    }
}

impl Drop for Mapping {
    fn drop(&mut self) {
        unsafe {
            UnmapViewOfFile(self.view);
            CloseHandle(self.handle);
        }
    }
}

fn u32_at(b: &[u8], o: usize) -> u32 {
    b.get(o..o + 4).map(|s| u32::from_le_bytes(s.try_into().unwrap())).unwrap_or(0)
}
fn f32_at(b: &[u8], o: usize) -> f32 {
    f32::from_bits(u32_at(b, o))
}
fn cstr_at(b: &[u8], o: usize, max: usize) -> String {
    let s = b.get(o..(o + max).min(b.len())).unwrap_or(&[]);
    let end = s.iter().position(|&c| c == 0).unwrap_or(s.len());
    String::from_utf8_lossy(&s[..end]).into_owned()
}

// ---------------------------------------------------------------- RTSS

#[derive(Clone, Debug)]
pub struct RtssApp {
    pub pid: u32,
    pub name: String,
    pub api: Option<&'static str>,
    pub fps: f32,
    pub frametime_ms: f32,
}

/// `None` when RTSS is not running.
pub fn read_rtss() -> Option<Vec<RtssApp>> {
    let m = Mapping::open("RTSSSharedMemoryV2")?;
    let b = m.bytes();
    if u32_at(b, 0) != 0x5254_5353 {
        return None; // 'RTSS'
    }
    let entry_size = u32_at(b, 8) as usize;
    let arr_off = u32_at(b, 12) as usize;
    let arr_n = u32_at(b, 16) as usize;
    let mut apps = Vec::new();
    for i in 0..arr_n {
        let o = arr_off + i * entry_size;
        if o + 284 > b.len() {
            break;
        }
        let pid = u32_at(b, o);
        if pid == 0 {
            continue;
        }
        let name = cstr_at(b, o + 4, 260);
        let flags = u32_at(b, o + 264);
        let t0 = u32_at(b, o + 268);
        let t1 = u32_at(b, o + 272);
        let frames = u32_at(b, o + 276);
        let ft_us = u32_at(b, o + 280);
        let fps = if t1 > t0 { 1000.0 * frames as f32 / (t1 - t0) as f32 } else { 0.0 };
        let api = match flags & 0xFFFF {
            0x1 => Some("OpenGL"),
            0x2 => Some("DirectDraw"),
            0x3 => Some("DirectX 8"),
            0x4 => Some("DirectX 9"),
            0x5 => Some("DirectX 9Ex"),
            0x6 => Some("DirectX 10"),
            0x7 => Some("DirectX 11"),
            0x8 => Some("DirectX 12"),
            0x9 => Some("DirectX 12 AFR"),
            0xA => Some("Vulkan"),
            _ => None,
        };
        apps.push(RtssApp { pid, name, api, fps, frametime_ms: ft_us as f32 / 1000.0 });
    }
    Some(apps)
}

// ---------------------------------------------------------------- MSI Afterburner

#[derive(Clone, Debug)]
pub struct MahmEntry {
    pub name: String,
    pub units: String,
    pub value: f32,
}

/// `None` when Afterburner is not running.
pub fn read_afterburner() -> Option<Vec<MahmEntry>> {
    let m = Mapping::open("MAHMSharedMemory")?;
    let b = m.bytes();
    if u32_at(b, 0) != 0x4D41_484D {
        return None; // 'MAHM'
    }
    let header = u32_at(b, 8) as usize;
    let n = u32_at(b, 12) as usize;
    let esize = u32_at(b, 16) as usize;
    let mut out = Vec::new();
    for i in 0..n {
        let o = header + i * esize;
        if o + 1304 > b.len() {
            break;
        }
        let value = f32_at(b, o + 1300);
        if !value.is_finite() || value >= f32::MAX / 2.0 {
            continue;
        }
        out.push(MahmEntry { name: cstr_at(b, o, 260), units: cstr_at(b, o + 260, 260), value });
    }
    Some(out)
}

/// Hottest CPU temperature that Afterburner reports.
pub fn afterburner_cpu_temp(entries: &[MahmEntry]) -> Option<f32> {
    entries
        .iter()
        .filter(|e| {
            let n = e.name.to_lowercase();
            n.contains("cpu") && n.contains("temp") && !n.contains("gpu")
        })
        .map(|e| e.value)
        .filter(|v| *v > 0.0 && *v < 130.0)
        .reduce(f32::max)
}

pub fn afterburner_cpu_power(entries: &[MahmEntry]) -> Option<f32> {
    entries
        .iter()
        .find(|e| {
            let n = e.name.to_lowercase();
            n.starts_with("cpu") && n.contains("power")
        })
        .map(|e| e.value)
}

// ---------------------------------------------------------------- PresentMon

#[derive(Clone, Debug)]
pub struct Frame {
    pub at: Instant,
    pub frametime: f32,
    pub displayed: Option<f32>,
    pub gpu_busy: Option<f32>,
    pub cpu_busy: Option<f32>,
    pub latency: Option<f32>,
    pub frame_type: Option<String>,
}

#[derive(Default)]
pub struct PmState {
    pub running: bool,
    /// Windows refused the trace session PresentMon needs. A kernel anti-cheat can cause this.
    pub denied: bool,
    pub tool: String,
    pub runtime: String,
    pub present_mode: String,
    pub frames: VecDeque<Frame>,
    pub frame_types: Vec<String>,
    /// Every frame since a benchmark started; `None` when no benchmark is running.
    pub record: Option<Vec<Frame>>,
}

/// The trace session PresentMon runs under.
const SESSION: &str = "GameStatMonitor";

pub struct PresentMon {
    pub state: Arc<Mutex<PmState>>,
    child: Arc<Mutex<Option<Child>>>,
    stop: Arc<std::sync::atomic::AtomicBool>,
}

fn presentmon_candidates() -> Vec<PathBuf> {
    // A copy next to this app wins over the ones that GPU software installs.
    let own = std::env::current_exe().ok().and_then(|e| Some(e.parent()?.join("PresentMon.exe")));
    own.into_iter().chain([
        r"C:\Program Files\AMD\CNext\CNext\PresentMon-x64.exe",
        r"C:\Program Files\Intel\PresentMon\PresentMonConsoleApplication\PresentMon-2.3.0-x64.exe",
        r"C:\Program Files\NVIDIA Corporation\FrameView\bin\PresentMon_x64.exe",
        r"C:\Program Files\NVIDIA Corporation\FrameViewSDK\bin\PresentMon_x64.exe",
    ].map(PathBuf::from))
    .filter(|p| p.exists())
    .collect()
}

impl PresentMon {
    pub fn start(pid: u32) -> Self {
        let state = Arc::new(Mutex::new(PmState::default()));
        let child: Arc<Mutex<Option<Child>>> = Arc::new(Mutex::new(None));
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (st, ch, sp) = (state.clone(), child.clone(), stop.clone());
        std::thread::spawn(move || {
            use std::sync::atomic::Ordering;
            while !sp.load(Ordering::Relaxed) {
                'tools: for exe in presentmon_candidates() {
                    for frame_type in [true, false] {
                        if sp.load(Ordering::Relaxed) || !crate::win::process_alive(pid) {
                            return;
                        }
                        if run_one(&exe, pid, frame_type, &st, &ch, &sp) {
                            return; // ran fine until the game or we stopped
                        }
                        if st.lock().unwrap().denied {
                            break 'tools; // the refusal is system-wide: another PresentMon won't help
                        }
                    }
                }
                let wait = if st.lock().unwrap().denied { 60 } else { 5 };
                for _ in 0..wait {
                    if sp.load(Ordering::Relaxed) {
                        return;
                    }
                    std::thread::sleep(Duration::from_secs(1));
                }
            }
        });
        PresentMon { state, child, stop }
    }
}

/// Does PresentMon's error output say that Windows refused the trace session?
fn trace_denied(stderr: &str) -> bool {
    stderr.lines().any(|l| {
        let l = l.to_lowercase();
        l.starts_with("error") && l.contains("trace session") && l.contains("access denied")
    })
}

/// Returns true when this PresentMon produced data (so don't fall back to another one).
fn run_one(
    exe: &PathBuf,
    pid: u32,
    frame_type: bool,
    st: &Arc<Mutex<PmState>>,
    ch: &Arc<Mutex<Option<Child>>>,
    stop: &Arc<std::sync::atomic::AtomicBool>,
) -> bool {
    let mut cmd = Command::new(exe);
    cmd.args([
        "--process_id",
        &pid.to_string(),
        "--output_stdout",
        "--no_console_stats",
        "--session_name",
        SESSION,
        "--stop_existing_session",
        "--terminate_on_proc_exit",
    ]);
    if frame_type {
        cmd.arg("--track_frame_type");
    }
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped()).stdin(Stdio::null()).creation_flags(0x0800_0000 | 0x0000_4000); // no window, below-normal priority
    let Ok(mut c) = cmd.spawn() else { return false };
    crate::win::tie_child_to_us(&c);
    let stdout = c.stdout.take().unwrap();
    // Drained on its own thread so a chatty PresentMon can't block on a full pipe.
    let mut stderr = c.stderr.take().unwrap();
    let errors = std::thread::spawn(move || {
        let mut b = Vec::new();
        let _ = std::io::Read::read_to_end(&mut stderr, &mut b);
        String::from_utf8_lossy(&b).into_owned()
    });
    *ch.lock().unwrap() = Some(c);
    let mut lines = BufReader::new(stdout).lines();
    let Some(Ok(header)) = lines.next() else {
        kill(ch);
        st.lock().unwrap().denied = errors.join().is_ok_and(|e| trace_denied(&e));
        return false;
    };
    let cols: Vec<String> = header.split(',').map(|s| s.trim().to_string()).collect();
    let idx = |names: &[&str]| names.iter().find_map(|n| cols.iter().position(|c| c == n));
    let i_ft = idx(&["FrameTime", "MsBetweenPresents"]);
    let Some(i_ft) = i_ft else {
        kill(ch);
        return false;
    };
    let i_disp = idx(&["DisplayedTime", "MsBetweenDisplayChange"]);
    let i_gpu = idx(&["GPUBusy", "MsGPUActive", "MsGPUBusy"]);
    let i_cpu = idx(&["CPUBusy", "MsCPUBusy"]);
    let i_lat = idx(&["DisplayLatency", "MsUntilDisplayed"]);
    let i_type = idx(&["FrameType"]);
    let i_rt = idx(&["PresentRuntime", "Runtime"]);
    let i_mode = idx(&["PresentMode"]);
    {
        let mut s = st.lock().unwrap();
        s.running = true;
        s.denied = false;
        s.tool = exe.parent().and_then(|p| p.file_name()).map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    }
    let num = |v: &Vec<&str>, i: Option<usize>| -> Option<f32> {
        i.and_then(|i| v.get(i)).and_then(|s| s.parse::<f32>().ok()).filter(|x| x.is_finite() && *x >= 0.0)
    };
    for line in lines {
        if stop.load(std::sync::atomic::Ordering::Relaxed) {
            break;
        }
        let Ok(line) = line else { break };
        let v: Vec<&str> = line.split(',').collect();
        let Some(ft) = num(&v, Some(i_ft)) else { continue };
        let frame_type = i_type.and_then(|i| v.get(i)).map(|s| s.to_string()).filter(|s| !s.is_empty() && s != "NA");
        let f = Frame {
            at: Instant::now(),
            frametime: ft,
            displayed: num(&v, i_disp),
            gpu_busy: num(&v, i_gpu),
            cpu_busy: num(&v, i_cpu),
            latency: num(&v, i_lat),
            frame_type: frame_type.clone(),
        };
        let mut s = st.lock().unwrap();
        if let Some(rt) = i_rt.and_then(|i| v.get(i)) {
            s.runtime = rt.to_string();
        }
        if let Some(m) = i_mode.and_then(|i| v.get(i)) {
            s.present_mode = m.to_string();
        }
        if let Some(t) = frame_type {
            if !s.frame_types.contains(&t) {
                s.frame_types.push(t);
            }
        }
        if let Some(r) = s.record.as_mut() {
            if r.len() < 2_000_000 {
                r.push(f.clone());
            }
        }
        s.frames.push_back(f);
        // Keep just enough for the 10 s lows window.
        let cutoff = Instant::now() - Duration::from_secs(11);
        while s.frames.front().is_some_and(|f| f.at < cutoff) || s.frames.len() > 8000 {
            s.frames.pop_front();
        }
    }
    st.lock().unwrap().running = false;
    kill(ch);
    true
}

fn kill(ch: &Arc<Mutex<Option<Child>>>) {
    if let Some(mut c) = ch.lock().unwrap().take() {
        let _ = c.kill();
        let _ = c.wait();
        // Killed, so it could not end its trace. Windows would keep that running with nobody
        // reading it, and then every other PresentMon on the PC gets no frames.
        crate::win::stop_trace(SESSION);
    }
}

impl Drop for PresentMon {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        kill(&self.child);
    }
}

/// How many of the presented frames the game rendered, and how many frame generation added.
#[derive(Clone, Copy, Debug)]
pub struct FgSplit {
    /// Frames the game itself rendered per second.
    pub base: f32,
    /// Frames added per second by frame generation (or repeated by a pacing layer).
    pub generated: f32,
    pub multiplier: f32,
    /// true when the provider tagged each frame (XeSS FG, AMD); false when estimated from GPU work.
    pub tagged: bool,
    /// Average GPU busy time of the rendered frames only, in ms.
    pub base_gpu_ms: Option<f32>,
}

/// Split the last `window` of presents into rendered and generated frames.
///
/// PresentMon tags generated frames only for providers that report them (Intel XeSS FG, AMD).
/// DLSS FG frames arrive as ordinary "Application" presents, so otherwise the split is estimated:
/// a rendered frame carries the game's GPU work, while a generated (or repeated) one costs only
/// a small fraction of it. The estimate is returned only when the two groups are clearly apart.
pub fn fg_split(frames: &VecDeque<Frame>, window: Duration) -> Option<FgSplit> {
    let now = Instant::now();
    let recent: Vec<&Frame> = frames.iter().rev().take_while(|f| now - f.at < window).collect();
    split_frames(&recent)
}

/// The same split over any set of frames (a whole benchmark run, for example).
pub fn split_frames(recent: &[&Frame]) -> Option<FgSplit> {
    if recent.len() < 30 {
        return None;
    }
    let secs = recent.iter().map(|f| f.frametime).sum::<f32>() / 1000.0;
    if secs <= 0.05 {
        return None;
    }
    let n = recent.len();
    let avg = |v: &[f32]| (!v.is_empty()).then(|| v.iter().sum::<f32>() / v.len() as f32);

    let tagged_gen = recent
        .iter()
        .filter(|f| f.frame_type.as_deref().is_some_and(|t| !t.eq_ignore_ascii_case("Application")))
        .count();
    let (real, tagged, base_gpu) = if tagged_gen > 0 {
        let g: Vec<f32> = recent.iter().filter(|f| f.frame_type.as_deref() == Some("Application")).filter_map(|f| f.gpu_busy).collect();
        (n - tagged_gen, true, avg(&g))
    } else {
        let mut g: Vec<f32> = recent.iter().filter_map(|f| f.gpu_busy).collect();
        if g.len() * 10 < n * 9 {
            return None;
        }
        g.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let heavy = g[g.len() * 9 / 10];
        if heavy < 2.0 {
            return None; // frames too light to tell apart
        }
        let cut = heavy * 0.35;
        let (hi, lo): (Vec<f32>, Vec<f32>) = g.iter().partition(|v| **v >= cut);
        let med = |v: &[f32]| v.get(v.len() / 2).copied().unwrap_or(0.0);
        if hi.is_empty() || lo.is_empty() || med(&lo) > med(&hi) * 0.25 {
            return None;
        }
        (hi.len(), false, avg(&hi))
    };
    let real = real.max(1);
    let multiplier = n as f32 / real as f32;
    if multiplier < 1.3 {
        return None;
    }
    Some(FgSplit {
        base: real as f32 / secs,
        generated: (n - real) as f32 / secs,
        multiplier,
        tagged,
        base_gpu_ms: base_gpu,
    })
}

/// FPS stats from the last `window` of frames: (avg fps, 1% low, 0.1% low, avg frametime).
pub fn frame_stats(frames: &VecDeque<Frame>, recent: Duration, lows_window: Duration) -> Option<(f32, f32, f32, f32)> {
    let now = Instant::now();
    let recent_ft: Vec<f32> = frames.iter().filter(|f| now - f.at <= recent).map(|f| f.frametime).collect();
    if recent_ft.is_empty() {
        return None;
    }
    let sum: f32 = recent_ft.iter().sum();
    let avg_ft = sum / recent_ft.len() as f32;
    let fps = 1000.0 / avg_ft.max(0.001);
    let mut all: Vec<f32> = frames.iter().filter(|f| now - f.at <= lows_window).map(|f| f.frametime).collect();
    all.sort_by(|a, b| b.partial_cmp(a).unwrap());
    let low = |pct: f32| -> f32 {
        let n = ((all.len() as f32 * pct).ceil() as usize).max(1).min(all.len());
        let worst: f32 = all[..n].iter().sum::<f32>() / n as f32;
        1000.0 / worst.max(0.001)
    };
    Some((fps, low(0.01), low(0.001), avg_ft))
}

// ---------------------------------------------------------------- ACPI thermal zones (no admin)

/// Thermal zones from the "Thermal Zone Information" performance counters, in °C.
///
/// Each read makes the firmware evaluate ACPI methods, often through the embedded controller,
/// which can cause small DPC latency spikes on laptops. So it is read only every 5 s, and not
/// at all while LibreHardwareMonitor supplies temperatures.
pub fn spawn_thermal_poller(lhm: Arc<Mutex<LhmTemps>>) -> Arc<Mutex<Vec<(String, f32)>>> {
    use windows_sys::Win32::System::Performance::*;
    let shared = Arc::new(Mutex::new(Vec::new()));
    let out = shared.clone();
    std::thread::spawn(move || unsafe {
        crate::win::background_thread();
        let mut q: PDH_HQUERY = std::ptr::null_mut();
        if PdhOpenQueryW(std::ptr::null(), 0, &mut q) != 0 {
            return;
        }
        let path = wide(r"\Thermal Zone Information(*)\High Precision Temperature");
        let mut c: PDH_HCOUNTER = std::ptr::null_mut();
        if PdhAddEnglishCounterW(q, path.as_ptr(), 0, &mut c) != 0 {
            return;
        }
        loop {
            if lhm.lock().unwrap().cpu.is_some() {
                out.lock().unwrap().clear();
                std::thread::sleep(Duration::from_secs(5));
                continue;
            }
            PdhCollectQueryData(q);
            let (mut size, mut count) = (0u32, 0u32);
            PdhGetFormattedCounterArrayW(c, PDH_FMT_DOUBLE, &mut size, &mut count, std::ptr::null_mut());
            if size > 0 {
                let mut buf = vec![0u8; size as usize];
                let items = buf.as_mut_ptr() as *mut PDH_FMT_COUNTERVALUE_ITEM_W;
                if PdhGetFormattedCounterArrayW(c, PDH_FMT_DOUBLE, &mut size, &mut count, items) == 0 {
                    let mut v = Vec::new();
                    for i in 0..count as usize {
                        let it = &*items.add(i);
                        let mut n = 0;
                        while *it.szName.add(n) != 0 {
                            n += 1;
                        }
                        let name = String::from_utf16_lossy(std::slice::from_raw_parts(it.szName, n));
                        let name = name.trim_start_matches(r"\_TZ.").to_string();
                        let k = it.FmtValue.Anonymous.doubleValue / 10.0;
                        let celsius = (k - 273.15) as f32;
                        if celsius > 1.0 && celsius < 130.0 {
                            v.push((name, celsius));
                        }
                    }
                    *out.lock().unwrap() = v;
                }
            }
            std::thread::sleep(Duration::from_secs(5));
        }
    });
    shared
}

/// Every temperature Afterburner exposes, e.g. GPU hot spot or memory when the driver reports them.
pub fn afterburner_temps(entries: &[MahmEntry]) -> Vec<(String, f32)> {
    entries
        .iter()
        .filter(|e| e.units.contains('C') && e.name.to_lowercase().contains("temp"))
        .filter(|e| e.value > 0.0 && e.value < 130.0)
        .map(|e| (e.name.clone(), e.value))
        .collect()
}

// ---------------------------------------------------------------- LibreHardwareMonitor

#[derive(Clone, Default)]
pub struct LhmTemps {
    pub running: bool,
    pub cpu: Option<f32>,
    /// (label, °C) for every other temperature sensor LHM publishes.
    pub all: Vec<(String, f32)>,
}

/// The CPU's own sensor, best name first.
fn cpu_sensor_rank(name: &str) -> usize {
    ["Core (Tctl/Tdie)", "Tctl/Tdie", "Package", "CPU Package", "Tctl", "Core (Tdie)", "Tdie"].iter().position(|n| *n == name).unwrap_or(99)
}

/// `(sensor name, hardware name, sensor id, °C)` rows into what the app shows.
fn lhm_temps(rows: impl Iterator<Item = (String, String, String, f32)>) -> LhmTemps {
    let mut t = LhmTemps { running: true, ..Default::default() };
    let mut pick: Option<(usize, f32, usize)> = None;
    for (name, hw, id, v) in rows.filter(|r| r.3 > 1.0 && r.3 < 130.0) {
        // Drives list their limits among the readings.
        if matches!(name.as_str(), "Warning Temperature" | "Critical Temperature") {
            continue;
        }
        if id.contains("cpu") {
            let rank = cpu_sensor_rank(&name);
            if pick.is_none_or(|(r0, v0, _)| rank < r0 || (rank == r0 && v > v0)) {
                pick = Some((rank, v, t.all.len()));
            }
        }
        t.all.push((format!("{name} · {hw}"), v));
    }
    if let Some((_, v, at)) = pick {
        t.cpu = Some(v);
        t.all.remove(at);
    }
    t
}

/// LHM's web page on this PC ("Options > Remote Web Server > Run", on port 8085).
const LHM_PAGE: std::net::SocketAddr = std::net::SocketAddr::new(std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST), 8085);

fn read_lhm_page() -> Option<LhmTemps> {
    use std::io::{Read, Write};
    let mut c = std::net::TcpStream::connect_timeout(&LHM_PAGE, Duration::from_millis(500)).ok()?;
    c.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
    // HTTP/1.0, so the answer comes in one piece rather than in chunks.
    c.write_all(b"GET /data.json HTTP/1.0\r\nHost: localhost:8085\r\nAccept-Encoding: identity\r\n\r\n").ok()?;
    let mut answer = Vec::new();
    c.take(4 << 20).read_to_end(&mut answer).ok()?;
    let answer = String::from_utf8_lossy(&answer);
    let (head, body) = answer.split_once("\r\n\r\n")?;
    // Another program could be using the port.
    (head.split(' ').nth(1) == Some("200") && body.contains("\"HardwareId\"")).then(|| parse_lhm_page(body))
}

/// The page is a tree of objects whose fields always come in the same order: a name in `Text`,
/// then `HardwareId`, or `SensorId`, `Type` and `RawValue`. So the text fields in order are enough.
fn parse_lhm_page(json: &str) -> LhmTemps {
    let (mut text, mut hw, mut id, mut kind) = (String::new(), String::new(), String::new(), String::new());
    let mut rows = Vec::new();
    for (key, value) in json_text_fields(json) {
        match key.as_str() {
            "Text" => text = value,
            "HardwareId" => hw = text.clone(),
            "SensorId" => id = value,
            "Type" => kind = value,
            // Always Celsius, with the decimal sign of the PC's language: "53,5 °C".
            "RawValue" if kind == "Temperature" => {
                let n: String = value.chars().take_while(|c| c.is_ascii_digit() || matches!(c, '.' | ',' | '-')).collect();
                if let Ok(v) = n.replace(',', ".").parse() {
                    rows.push((text.clone(), hw.clone(), id.clone(), v));
                }
            }
            _ => {}
        }
    }
    lhm_temps(rows.into_iter())
}

/// Every `"key": "value"` pair in the order it appears.
fn json_text_fields(json: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut key: Option<String> = None;
    let mut after_colon = false;
    let mut it = json.chars();
    while let Some(c) = it.next() {
        match c {
            '"' => {
                let mut s = String::new();
                while let Some(c) = it.next() {
                    match c {
                        '"' => break,
                        '\\' => match it.next() {
                            Some('u') => {
                                let hex: String = it.by_ref().take(4).collect();
                                s.push(u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32).unwrap_or('?'));
                            }
                            Some(e) => s.push(e),
                            None => break,
                        },
                        c => s.push(c),
                    }
                }
                match key.take() {
                    Some(k) if after_colon => out.push((k, s)),
                    _ => key = Some(s),
                }
                after_colon = false;
            }
            ':' => after_colon = true,
            c if c.is_whitespace() => {}
            _ => (key, after_colon) = (None, false),
        }
    }
    out
}

/// Reads LibreHardwareMonitor every 2 s: its web page, or WMI, which versions up to 0.9.4 had.
/// It must run as administrator for CPU sensors. Reconnects on its own if it starts later.
pub fn spawn_lhm_poller() -> Arc<Mutex<LhmTemps>> {
    use std::collections::HashMap;
    use wmi::{Variant, WMIConnection};
    let shared = Arc::new(Mutex::new(LhmTemps::default()));
    let out = shared.clone();
    std::thread::spawn(move || {
        crate::win::background_thread();
        let s = |m: &HashMap<String, Variant>, k: &str| match m.get(k) {
            Some(Variant::String(v)) => v.clone(),
            _ => String::new(),
        };
        let f = |m: &HashMap<String, Variant>, k: &str| match m.get(k) {
            Some(Variant::R4(v)) => Some(*v),
            Some(Variant::R8(v)) => Some(*v as f32),
            _ => None,
        };
        loop {
            while let Some(t) = read_lhm_page() {
                *out.lock().unwrap() = t;
                std::thread::sleep(Duration::from_secs(2));
            }
            let Ok(con) = WMIConnection::with_namespace_path(r"root\LibreHardwareMonitor") else {
                *out.lock().unwrap() = LhmTemps::default();
                std::thread::sleep(Duration::from_secs(10));
                continue;
            };
            let mut hw_names: HashMap<String, String> = HashMap::new();
            let mut hw_at = Instant::now() - Duration::from_secs(60);
            loop {
                if hw_at.elapsed() > Duration::from_secs(30) {
                    hw_at = Instant::now();
                    if let Ok(rows) = con.raw_query::<HashMap<String, Variant>>("SELECT Identifier, Name FROM Hardware") {
                        hw_names = rows.iter().map(|r| (s(r, "Identifier"), s(r, "Name"))).collect();
                    }
                }
                let Ok(rows) = con.raw_query::<HashMap<String, Variant>>(
                    "SELECT Name, Parent, Value FROM Sensor WHERE SensorType='Temperature'",
                ) else {
                    break; // LHM went away; reconnect
                };
                *out.lock().unwrap() = lhm_temps(rows.iter().filter_map(|r| {
                    let parent = s(r, "Parent");
                    let hw = hw_names.get(&parent).cloned().unwrap_or_else(|| parent.trim_start_matches('/').to_string());
                    Some((s(r, "Name"), hw, parent, f(r, "Value")?))
                }));
                std::thread::sleep(Duration::from_secs(2));
            }
            *out.lock().unwrap() = LhmTemps::default();
            std::thread::sleep(Duration::from_secs(5));
        }
    });
    shared
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_temperatures_from_the_lhm_page() {
        let page = r#"{"id":0,"Text":"Sensor","Value":"Value","Children":[{"id":1,"Text":"PC","ImageURL":"a","Children":[
            {"id":2,"Text":"AMD \"Ryzen\" 9","Value":"","HardwareId":"/amdcpu/0","Children":[{"id":3,"Text":"Temperatures","Children":[
              {"id":4,"Text":"CCD1 (Tdie)","Value":"150 F","SensorId":"/amdcpu/0/temperature/3","Type":"Temperature","RawMin":"40.0 \u00B0C","RawValue":"66.0 \u00B0C","Children":[]},
              {"id":5,"Text":"Core (Tctl/Tdie)","Value":"127 F","SensorId":"/amdcpu/0/temperature/2","Type":"Temperature","RawValue":"53,5 \u00B0C","Children":[]},
              {"id":6,"Text":"Core Max","SensorId":"/amdcpu/0/load/1","Type":"Load","RawValue":"99.0 %","Children":[]}]}]},
            {"id":7,"Text":"SSD","HardwareId":"/nvme/0","Children":[
              {"id":8,"Text":"Composite","SensorId":"/nvme/0/temperature/0","Type":"Temperature","RawValue":"41.0 \u00B0C","Children":[]},
              {"id":10,"Text":"Warning Temperature","SensorId":"/nvme/0/temperature/10","Type":"Temperature","RawValue":"83.0 \u00B0C","Children":[]},
              {"id":9,"Text":"Broken","SensorId":"/nvme/0/temperature/1","Type":"Temperature","RawValue":" \u00B0C","Children":[]}]}]}]}"#;
        let t = parse_lhm_page(page);
        assert_eq!(t.cpu, Some(53.5)); // the CPU's main sensor, not the hottest one
        let all: Vec<(&str, f32)> = t.all.iter().map(|(n, v)| (n.as_str(), *v)).collect();
        assert_eq!(all, [("CCD1 (Tdie) · AMD \"Ryzen\" 9", 66.0), ("Composite · SSD", 41.0)]);
        // Anything else on that port.
        assert!(parse_lhm_page("<html>\"Text\": nothing").cpu.is_none());
    }

    fn frames(pattern: &[(f32, f32)], repeats: usize) -> VecDeque<Frame> {
        let now = Instant::now();
        (0..repeats)
            .flat_map(|_| pattern.iter().copied())
            .map(|(ft, gpu)| Frame { at: now, frametime: ft, displayed: None, gpu_busy: Some(gpu), cpu_busy: None, latency: None, frame_type: None })
            .collect()
    }

    #[test]
    fn recognises_a_refused_trace() {
        // PresentMon's own output with Apex Legends running; the warning alone is harmless.
        let warning = "warning: PresentMon requires elevated privilege in order to query processes that are\n";
        assert!(!trace_denied(warning));
        assert!(trace_denied(&format!("{warning}error: failed to start trace session: access denied.\r\n")));
        assert!(!trace_denied(""));
    }

    #[test]
    fn cyberpunk_capture_reads_as_six_x() {
        // Recorded from the game: 1 heavy frame (~15 ms GPU) then 5 cheap presents per cycle.
        let f = frames(&[(17.0, 15.7), (1.8, 1.3), (2.4, 1.3), (3.5, 1.4), (1.6, 1.6), (1.1, 0.2)], 60);
        let s = fg_split(&f, Duration::from_secs(2)).expect("frame gen detected");
        assert!((s.multiplier - 6.0).abs() < 0.01, "{s:?}");
        assert!((s.base - 1000.0 / 27.4).abs() < 0.5, "{s:?}");
        assert!(!s.tagged);
    }

    #[test]
    fn dlss_fg_two_x() {
        let f = frames(&[(8.0, 12.0), (8.0, 0.9)], 100);
        let s = fg_split(&f, Duration::from_secs(2)).expect("frame gen detected");
        assert!((s.multiplier - 2.0).abs() < 0.01, "{s:?}");
        assert!((s.base - 62.5).abs() < 0.5 && (s.generated - 62.5).abs() < 0.5, "{s:?}");
    }

    #[test]
    fn normal_game_is_not_frame_gen() {
        // Uneven but real work on every frame, with an occasional light frame.
        let f = frames(&[(7.0, 6.1), (9.0, 8.4), (6.5, 5.2), (11.0, 9.9), (7.5, 6.6), (6.0, 1.0)], 60);
        assert!(fg_split(&f, Duration::from_secs(2)).is_none());
    }

    #[test]
    fn tagged_frames_win() {
        let now = Instant::now();
        let f: VecDeque<Frame> = (0..200)
            .map(|i| Frame {
                at: now,
                frametime: 5.0,
                displayed: None,
                gpu_busy: Some(4.0),
                cpu_busy: None,
                latency: None,
                frame_type: Some(if i % 2 == 0 { "Application".into() } else { "Intel XeSS-FG".into() }),
            })
            .collect();
        let s = fg_split(&f, Duration::from_secs(2)).expect("tagged");
        assert!(s.tagged && (s.multiplier - 2.0).abs() < 0.01, "{s:?}");
    }
}
