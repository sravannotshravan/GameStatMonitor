//! Which graphics card the game really runs on. Windows counts GPU time per process and per
//! adapter (the numbers behind Task Manager's GPU column), so on a PC with two GPUs the busier
//! one is the one in use. Nothing is opened or read in the game itself.

use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use windows_sys::Win32::System::Performance::*;
use windows_sys::core::{GUID, HRESULT};

use crate::win::wide;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Brand {
    Nvidia,
    Amd,
    Intel,
    #[default]
    Other,
}

impl Brand {
    pub fn of(name: &str) -> Brand {
        let n = name.to_lowercase();
        let has = |w: &[&str]| w.iter().any(|w| n.contains(w));
        if has(&["nvidia", "geforce"]) {
            Brand::Nvidia
        } else if has(&["amd", "radeon", "ryzen"]) {
            Brand::Amd
        } else if has(&["intel"]) {
            Brand::Intel
        } else {
            Brand::Other
        }
    }
}

/// The adapter's id in the counters: (high, low) parts of its LUID.
type Luid = (u32, u32);

#[derive(Clone, Debug)]
pub struct Adapter {
    luid: Luid,
    pub name: String,
    dedicated: u64,
    shared: u64,
}

/// The GPU the game is using right now.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct InUse {
    pub name: String,
    /// The game's own load on it, percent.
    pub load: f32,
    pub vram_gb: f32,
    pub vram_total_gb: f32,
}

// ---------------------------------------------------------------- adapters (DXGI)

type Ptr = *mut c_void;

#[link(name = "dxgi", kind = "raw-dylib")]
unsafe extern "system" {
    fn CreateDXGIFactory1(iid: *const GUID, out: *mut Ptr) -> HRESULT;
}

const IID_IDXGI_FACTORY1: GUID = GUID::from_u128(0x770AAE78_F26F_4DBA_A829_253C83D1B387);
const ADAPTER_FLAG_SOFTWARE: u32 = 2;

#[repr(C)]
struct AdapterDesc1 {
    description: [u16; 128],
    vendor_id: u32,
    device_id: u32,
    sub_sys_id: u32,
    revision: u32,
    dedicated_video: usize,
    dedicated_system: usize,
    shared_system: usize,
    luid_low: u32,
    luid_high: u32,
    flags: u32,
}

/// Method `i` of a COM object.
unsafe fn method(p: Ptr, i: usize) -> Ptr {
    unsafe { *(*(p as *mut *const Ptr)).add(i) }
}
unsafe fn release(p: Ptr) {
    unsafe {
        let f: unsafe extern "system" fn(Ptr) -> u32 = std::mem::transmute(method(p, 2));
        f(p);
    }
}

pub fn adapters() -> Vec<Adapter> {
    let mut out = Vec::new();
    unsafe {
        let mut factory: Ptr = std::ptr::null_mut();
        if CreateDXGIFactory1(&IID_IDXGI_FACTORY1, &mut factory) < 0 || factory.is_null() {
            return out;
        }
        // IDXGIFactory1::EnumAdapters1 and IDXGIAdapter1::GetDesc1.
        let enumerate: unsafe extern "system" fn(Ptr, u32, *mut Ptr) -> HRESULT = std::mem::transmute(method(factory, 12));
        for i in 0..16 {
            let mut a: Ptr = std::ptr::null_mut();
            if enumerate(factory, i, &mut a) < 0 || a.is_null() {
                break;
            }
            let describe: unsafe extern "system" fn(Ptr, *mut AdapterDesc1) -> HRESULT = std::mem::transmute(method(a, 10));
            let mut d: AdapterDesc1 = std::mem::zeroed();
            if describe(a, &mut d) >= 0 && d.flags & ADAPTER_FLAG_SOFTWARE == 0 {
                let len = d.description.iter().position(|c| *c == 0).unwrap_or(d.description.len());
                out.push(Adapter {
                    luid: (d.luid_high, d.luid_low),
                    name: String::from_utf16_lossy(&d.description[..len]),
                    dedicated: d.dedicated_video as u64,
                    shared: d.shared_system as u64,
                });
            }
            release(a);
        }
        release(factory);
    }
    out
}

// ---------------------------------------------------------------- per-process counters (PDH)

/// `pid_35696_luid_0x00000000_0x000199CE_phys_0_eng_0_engtype_3D` -> (0, 0x199ce)
fn parse_luid(instance: &str) -> Option<Luid> {
    let mut parts = instance.split("luid_").nth(1)?.split('_');
    let mut hex = || u32::from_str_radix(parts.next()?.trim_start_matches("0x"), 16).ok();
    Some((hex()?, hex()?))
}

struct Query {
    query: PDH_HQUERY,
    engine: PDH_HCOUNTER,
    dedicated: PDH_HCOUNTER,
    shared: PDH_HCOUNTER,
}

impl Query {
    fn new(pid: u32) -> Option<Query> {
        unsafe {
            let mut q = Query { query: std::ptr::null_mut(), engine: std::ptr::null_mut(), dedicated: std::ptr::null_mut(), shared: std::ptr::null_mut() };
            if PdhOpenQueryW(std::ptr::null(), 0, &mut q.query) != 0 {
                return None;
            }
            let add = |path: String, c: &mut PDH_HCOUNTER| PdhAddEnglishCounterW(q.query, wide(&path).as_ptr(), 0, c) == 0;
            let (mut e, mut d, mut s) = (std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut());
            let ok = add(format!(r"\GPU Engine(pid_{pid}_*)\Utilization Percentage"), &mut e);
            add(format!(r"\GPU Process Memory(pid_{pid}_*)\Dedicated Usage"), &mut d);
            add(format!(r"\GPU Process Memory(pid_{pid}_*)\Shared Usage"), &mut s);
            (q.engine, q.dedicated, q.shared) = (e, d, s);
            // The first reading only sets the starting point.
            (ok && PdhCollectQueryData(q.query) == 0).then_some(q)
        }
    }

    /// The counter's value per adapter, with several values for one adapter joined by `join`.
    fn read(&self, c: PDH_HCOUNTER, join: fn(f64, f64) -> f64) -> HashMap<Luid, f64> {
        let mut out = HashMap::new();
        if c.is_null() {
            return out;
        }
        unsafe {
            let (mut size, mut count) = (0u32, 0u32);
            if PdhGetFormattedCounterArrayW(c, PDH_FMT_DOUBLE, &mut size, &mut count, std::ptr::null_mut()) != PDH_MORE_DATA {
                return out;
            }
            // u64 keeps the items aligned; the names are stored after them in the same buffer.
            let mut buf = vec![0u64; (size as usize).div_ceil(8)];
            let items = buf.as_mut_ptr() as *mut PDH_FMT_COUNTERVALUE_ITEM_W;
            if PdhGetFormattedCounterArrayW(c, PDH_FMT_DOUBLE, &mut size, &mut count, items) != 0 {
                return out;
            }
            for it in std::slice::from_raw_parts(items, count as usize) {
                if it.FmtValue.CStatus > 1 {
                    continue; // neither valid nor new data
                }
                let mut n = 0;
                while *it.szName.add(n) != 0 {
                    n += 1;
                }
                if let Some(l) = parse_luid(&String::from_utf16_lossy(std::slice::from_raw_parts(it.szName, n))) {
                    let v = it.FmtValue.Anonymous.doubleValue;
                    out.entry(l).and_modify(|o| *o = join(*o, v)).or_insert(v);
                }
            }
        }
        out
    }
}

impl Drop for Query {
    fn drop(&mut self) {
        unsafe { PdhCloseQuery(self.query) };
    }
}

/// The busiest adapter, staying with the current one unless another is clearly busier.
fn pick(load: &HashMap<Luid, f64>, now: Option<Luid>) -> Option<Luid> {
    let Some((best, top)) = load.iter().map(|(l, v)| (*l, *v)).max_by(|a, b| a.1.total_cmp(&b.1)) else { return now };
    let current = now.and_then(|l| load.get(&l)).copied().unwrap_or(0.0);
    if top > 1.0 && top > current * 1.3 { Some(best) } else { now }
}

/// Watches the process in `pid` (0 = none) and keeps the result up to date.
pub fn spawn_watch(pid: Arc<AtomicU32>) -> Arc<Mutex<Option<InUse>>> {
    let shared = Arc::new(Mutex::new(None));
    let out = shared.clone();
    std::thread::spawn(move || {
        crate::win::background_thread();
        let mut known = adapters();
        let mut watching: Option<(u32, Query)> = None;
        let mut now: Option<Luid> = None;
        loop {
            std::thread::sleep(Duration::from_secs(1));
            let p = pid.load(Ordering::Relaxed);
            if watching.as_ref().map(|w| w.0).unwrap_or(0) != p {
                (watching, now) = ((p != 0).then(|| Query::new(p)).flatten().map(|q| (p, q)), None);
                *out.lock().unwrap() = None;
                continue;
            }
            let Some((_, q)) = &watching else { continue };
            if unsafe { PdhCollectQueryData(q.query) } != 0 {
                continue;
            }
            // Engines work side by side, so the busiest one is the load, as in Task Manager.
            let load = q.read(q.engine, f64::max);
            now = pick(&load, now);
            let Some(l) = now else { continue };
            if !known.iter().any(|a| a.luid == l) {
                known = adapters(); // a GPU was added, or its driver restarted
            }
            let Some(a) = known.iter().find(|a| a.luid == l) else { continue };
            let gb = |b: f64| (b / 1073741824.0) as f32;
            let at = |c| q.read(c, |a, b| a + b).get(&l).copied().unwrap_or(0.0);
            // Integrated graphics work mostly from system memory.
            let integrated = a.dedicated < 2 << 30;
            let (used, total) = if integrated { (at(q.dedicated) + at(q.shared), a.dedicated + a.shared) } else { (at(q.dedicated), a.dedicated) };
            *out.lock().unwrap() =
                Some(InUse { name: a.name.clone(), load: load.get(&l).copied().unwrap_or(0.0).clamp(0.0, 100.0) as f32, vram_gb: gb(used), vram_total_gb: gb(total as f64) });
        }
    });
    shared
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counter_names_give_the_adapter() {
        assert_eq!(parse_luid("pid_35696_luid_0x00000000_0x000199CE_phys_0_eng_0_engtype_3D"), Some((0, 0x199ce)));
        assert_eq!(parse_luid("pid_1_luid_0x00000001_0x0000000A_phys_0"), Some((1, 10)));
        assert_eq!(parse_luid("_Total"), None);
    }

    #[test]
    fn busiest_gpu_wins_without_flickering() {
        let (a, b) = ((0, 1), (0, 2));
        let load = |x: f64, y: f64| HashMap::from([(a, x), (b, y)]);
        assert_eq!(pick(&load(0.2, 0.1), None), None); // idle: not known yet
        assert_eq!(pick(&load(3.0, 80.0), None), Some(b));
        assert_eq!(pick(&load(50.0, 45.0), Some(b)), Some(b)); // close: stay
        assert_eq!(pick(&load(80.0, 5.0), Some(b)), Some(a));
        assert_eq!(pick(&load(0.0, 0.0), Some(a)), Some(a)); // paused game
        assert_eq!(pick(&HashMap::new(), Some(a)), Some(a)); // no reading this time
    }

    #[test]
    fn brands_from_names() {
        assert_eq!(Brand::of("NVIDIA GeForce RTX 4060 Laptop GPU"), Brand::Nvidia);
        assert_eq!(Brand::of("AMD Radeon(TM) 890M Graphics"), Brand::Amd);
        assert_eq!(Brand::of("13th Gen Intel(R) Core(TM) i7-13700K"), Brand::Intel);
        assert_eq!(Brand::of("Snapdragon X Elite"), Brand::Other);
    }
}
