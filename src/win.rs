//! Thin Win32 helpers: monitors, windows, processes, exe imports, icons, version info, power, DWM thumbnails.

use std::ffi::c_void;
use std::path::{Path, PathBuf};

use windows_sys::Win32::Foundation::*;
use windows_sys::core::BOOL;
use windows_sys::Win32::Graphics::Dwm::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::Storage::FileSystem::*;
use windows_sys::Win32::System::Diagnostics::ToolHelp::*;
use windows_sys::Win32::System::Power::*;
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::UI::HiDpi::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn from_wide(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

pub fn set_dpi_aware() {
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}
impl Rect {
    pub fn w(&self) -> i32 {
        self.right - self.left
    }
    pub fn h(&self) -> i32 {
        self.bottom - self.top
    }
}
impl From<RECT> for Rect {
    fn from(r: RECT) -> Self {
        Rect { left: r.left, top: r.top, right: r.right, bottom: r.bottom }
    }
}

#[derive(Clone, Debug)]
pub struct Monitor {
    pub rect: Rect,
    pub primary: bool,
    pub dpi: u32,
}

unsafe extern "system" fn enum_mon(hmon: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> BOOL {
    unsafe {
        let list = &mut *(data as *mut Vec<Monitor>);
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(hmon, &mut mi) != 0 {
            let (mut dx, mut dy) = (96u32, 96u32);
            GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
            list.push(Monitor {
                rect: mi.rcMonitor.into(),
                primary: mi.dwFlags & MONITORINFOF_PRIMARY != 0,
                dpi: dx.max(96),
            });
        }
        1
    }
}

pub fn monitors() -> Vec<Monitor> {
    let mut list: Vec<Monitor> = Vec::new();
    unsafe {
        EnumDisplayMonitors(std::ptr::null_mut(), std::ptr::null(), Some(enum_mon), &mut list as *mut _ as LPARAM);
    }
    list
}

/// The screen for the dashboard: the one picked in the settings if it is still connected and
/// is not the main screen, else the first non-primary screen (a laptop panel, or a phone or
/// tablet used as a display). `None` on a single screen, so the dashboard never covers the game.
pub fn target_monitor() -> Option<Monitor> {
    let list = monitors();
    let pref = crate::settings::Settings::load().dash_screen;
    if let Some(m) = pref.parse::<usize>().ok().and_then(|i| list.get(i)).filter(|m| !m.primary) {
        return Some(m.clone());
    }
    list.into_iter().find(|m| !m.primary)
}

/// Developer switch (environment variable GSM_DEV_ANY_SCREEN=1): run the dashboard in a
/// window even on a single screen, for testing.
pub fn dev_any_screen() -> bool {
    std::env::var_os("GSM_DEV_ANY_SCREEN").is_some_and(|v| v == "1")
}

/// The monitor a window is on (mostly).
pub fn monitor_of(hwnd: HWND) -> Option<Monitor> {
    unsafe {
        let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if hmon.is_null() || GetMonitorInfoW(hmon, &mut mi) == 0 {
            return None;
        }
        let (mut dx, mut dy) = (96u32, 96u32);
        GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
        Some(Monitor { rect: mi.rcMonitor.into(), primary: mi.dwFlags & MONITORINFOF_PRIMARY != 0, dpi: dx.max(96) })
    }
}

/// Make an overlay window a bare click-through popup: no caption, frame, border or rounded
/// corners, never takes focus, not in Alt+Tab. Cheap to call often; it acts only on change.
pub fn fix_overlay_style(hwnd: HWND) {
    unsafe {
        let st = GetWindowLongPtrW(hwnd, GWL_STYLE);
        let frame = (WS_CAPTION | WS_SYSMENU | WS_THICKFRAME | WS_MINIMIZEBOX | WS_MAXIMIZEBOX) as isize;
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let want_ex = ex | (WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT) as isize;
        if st & frame == 0 && ex == want_ex {
            return;
        }
        SetWindowLongPtrW(hwnd, GWL_STYLE, (st & !frame) | WS_POPUP as isize);
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, want_ex);
        // Windows 11 draws a thin border and rounds the corners of top-level windows.
        let none: u32 = 0xFFFF_FFFE; // DWMWA_COLOR_NONE
        DwmSetWindowAttribute(hwnd, DWMWA_BORDER_COLOR as u32, &none as *const _ as *const c_void, 4);
        let square: i32 = 1; // DWMWCP_DONOTROUND
        DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE as u32, &square as *const _ as *const c_void, 4);
        SetWindowPos(hwnd, std::ptr::null_mut(), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED);
    }
}

/// Clip a window to its client area, hiding the 1-pixel frame strip Windows keeps (and
/// paints) above a borderless window's content.
pub fn clip_to_client(hwnd: HWND) {
    let (Some(w), Some(c)) = (window_rect(hwnd), client_rect_screen(hwnd)) else { return };
    unsafe {
        let rgn = CreateRectRgn(c.left - w.left, c.top - w.top, c.right - w.left, c.bottom - w.top);
        if SetWindowRgn(hwnd, rgn, 1) == 0 {
            DeleteObject(rgn as _);
        }
    }
}

/// Choose whether screen capture (recordings, screenshots, OBS) sees a window.
pub fn set_capture_visible(hwnd: HWND, visible: bool) {
    unsafe {
        SetWindowDisplayAffinity(hwnd, if visible { WDA_NONE } else { WDA_EXCLUDEFROMCAPTURE });
    }
}

/// Move an overlay (keeping its size) above other windows, or hide it.
pub fn show_overlay(hwnd: HWND, at: Option<(i32, i32)>) {
    unsafe {
        match at {
            Some((x, y)) => {
                SetWindowPos(hwnd, HWND_TOPMOST, x, y, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
            }
            None => {
                ShowWindow(hwnd, SW_HIDE);
            }
        }
    }
}

/// Keep this process out of the game's way: low scheduling priority plus Windows "efficiency
/// mode" (EcoQoS), which prefers efficient cores and low clocks for our threads.
pub fn low_impact(idle: bool) {
    unsafe {
        let me = GetCurrentProcess();
        SetPriorityClass(me, if idle { IDLE_PRIORITY_CLASS } else { BELOW_NORMAL_PRIORITY_CLASS });
        let st = PROCESS_POWER_THROTTLING_STATE {
            Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
            ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
            StateMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
        };
        SetProcessInformation(
            me,
            ProcessPowerThrottling,
            &st as *const _ as *const c_void,
            std::mem::size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
        );
        if idle {
            // Watcher: its single polling thread also gets the lowest disk and memory priority.
            // (Process-wide background mode would reset the idle priority class to normal.)
            SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN);
        }
    }
}

/// Lowest CPU, disk and memory priority for the calling thread, so its file reads and
/// sensor polls never compete with the game (for example while the game is loading).
pub fn background_thread() {
    unsafe {
        SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN);
    }
}

pub fn find_window(title: &str) -> HWND {
    let t = wide(title);
    unsafe { FindWindowW(std::ptr::null(), t.as_ptr()) }
}

/// Put our window borderless over `r` without ever taking focus from the game.
pub fn place_window(hwnd: HWND, r: Rect) {
    unsafe {
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex | WS_EX_NOACTIVATE as isize);
        SetWindowPos(
            hwnd,
            std::ptr::null_mut(),
            r.left,
            r.top,
            r.w(),
            r.h(),
            SWP_NOACTIVATE | SWP_NOZORDER | SWP_SHOWWINDOW | SWP_FRAMECHANGED,
        );
    }
}

pub fn window_rect(hwnd: HWND) -> Option<Rect> {
    unsafe {
        let mut r: RECT = std::mem::zeroed();
        (GetWindowRect(hwnd, &mut r) != 0).then(|| r.into())
    }
}

/// A window's client area (no title bar or borders) in screen coordinates.
pub fn client_rect_screen(hwnd: HWND) -> Option<Rect> {
    unsafe {
        let mut r: RECT = std::mem::zeroed();
        if GetClientRect(hwnd, &mut r) == 0 {
            return None;
        }
        let mut p = POINT { x: 0, y: 0 };
        ClientToScreen(hwnd, &mut p);
        Some(Rect { left: p.x, top: p.y, right: p.x + r.right, bottom: p.y + r.bottom })
    }
}

pub fn foreground_pid() -> Option<u32> {
    unsafe {
        let h = GetForegroundWindow();
        if h.is_null() {
            return None;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, &mut pid);
        (pid != 0).then_some(pid)
    }
}

struct EnumCtx {
    pid: u32,
    best: HWND,
    area: i64,
}

unsafe extern "system" fn enum_win(hwnd: HWND, data: LPARAM) -> BOOL {
    unsafe {
        let ctx = &mut *(data as *mut EnumCtx);
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid == ctx.pid && IsWindowVisible(hwnd) != 0 && GetWindow(hwnd, GW_OWNER).is_null() {
            let mut r: RECT = std::mem::zeroed();
            GetWindowRect(hwnd, &mut r);
            let area = (r.right - r.left) as i64 * (r.bottom - r.top) as i64;
            if area > ctx.area {
                ctx.area = area;
                ctx.best = hwnd;
            }
        }
        1
    }
}

/// Largest visible top-level window of a process.
pub fn main_window(pid: u32) -> Option<HWND> {
    let mut ctx = EnumCtx { pid, best: std::ptr::null_mut(), area: 0 };
    unsafe {
        EnumWindows(Some(enum_win), &mut ctx as *mut _ as LPARAM);
    }
    (!ctx.best.is_null()).then_some(ctx.best)
}

/// True when the window fills the whole monitor it is on (exclusive or borderless fullscreen).
pub fn covers_monitor(hwnd: HWND) -> bool {
    unsafe {
        let mut r: RECT = std::mem::zeroed();
        if GetWindowRect(hwnd, &mut r) == 0 {
            return false;
        }
        let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(hmon, &mut mi) == 0 {
            return false;
        }
        let m = mi.rcMonitor;
        r.left <= m.left && r.top <= m.top && r.right >= m.right && r.bottom >= m.bottom
    }
}

/// A maximized window (taskbar still visible): it covers its monitor's work area.
pub fn fills_work_area(hwnd: HWND) -> bool {
    unsafe {
        let mut r: RECT = std::mem::zeroed();
        if IsZoomed(hwnd) == 0 || GetWindowRect(hwnd, &mut r) == 0 {
            return false;
        }
        let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(hmon, &mut mi) == 0 {
            return false;
        }
        let m = mi.rcWork;
        r.left <= m.left && r.top <= m.top && r.right >= m.right && r.bottom >= m.bottom
    }
}

pub fn window_title(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    let n = unsafe { GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

pub fn is_minimized(hwnd: HWND) -> bool {
    unsafe { IsIconic(hwnd) != 0 }
}

pub fn process_path(pid: u32) -> Option<PathBuf> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut len);
        CloseHandle(h);
        (ok != 0).then(|| PathBuf::from(String::from_utf16_lossy(&buf[..len as usize])))
    }
}

pub fn process_alive(pid: u32) -> bool {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return false;
        }
        let mut code = 0u32;
        let ok = GetExitCodeProcess(h, &mut code);
        CloseHandle(h);
        ok != 0 && code == STILL_ACTIVE as u32
    }
}

/// Every running process as (pid, exe name).
pub fn process_list() -> Vec<(u32, String)> {
    let mut out = Vec::new();
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return out;
        }
        let mut e: PROCESSENTRY32W = std::mem::zeroed();
        e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        if Process32FirstW(snap, &mut e) != 0 {
            loop {
                out.push((e.th32ProcessID, from_wide(&e.szExeFile)));
                if Process32NextW(snap, &mut e) == 0 {
                    break;
                }
            }
        }
        CloseHandle(snap);
    }
    out
}

/// DLL names (lower case) the exe imports, read from the file on disk. Never opens the game
/// process, so anti-cheat sees nothing.
pub fn pe_imports(path: &Path) -> Vec<String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut out = Vec::new();
    let Ok(mut f) = std::fs::File::open(path) else { return out };
    let mut rd = |off: u64, len: usize| -> Option<Vec<u8>> {
        let mut b = vec![0u8; len];
        f.seek(SeekFrom::Start(off)).ok()?;
        f.read_exact(&mut b).ok()?;
        Some(b)
    };
    let u16_at = |b: &[u8], o: usize| u16::from_le_bytes([b[o], b[o + 1]]) as usize;
    let u32_at = |b: &[u8], o: usize| u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]) as usize;
    let Some(dos) = rd(0, 64) else { return out };
    if &dos[..2] != b"MZ" {
        return out;
    }
    let nt = u32_at(&dos, 0x3c) as u64;
    let Some(hdr) = rd(nt, 24 + 240) else { return out };
    if &hdr[..4] != b"PE\0\0" {
        return out;
    }
    let nsec = u16_at(&hdr, 6);
    let opt_size = u16_at(&hdr, 20);
    let opt = 24;
    let dd = match u16_at(&hdr, opt) {
        0x10b => opt + 96,
        0x20b => opt + 112,
        _ => return out,
    };
    let dir = |i: usize| (u32_at(&hdr, dd + i * 8), u32_at(&hdr, dd + i * 8 + 4));
    let (imp_rva, _) = dir(1);
    let (dly_rva, _) = dir(13);
    let Some(secs) = rd(nt + 24 + opt_size as u64, nsec * 40) else { return out };
    let to_off = |rva: usize| -> Option<u64> {
        (0..nsec).find_map(|i| {
            let o = i * 40;
            let (vsize, va, rawsz, raw) = (u32_at(&secs, o + 8), u32_at(&secs, o + 12), u32_at(&secs, o + 16), u32_at(&secs, o + 20));
            (rva >= va && rva < va + vsize.max(rawsz)).then(|| (rva - va + raw) as u64)
        })
    };
    let read_name = |rva: usize, rd: &mut dyn FnMut(u64, usize) -> Option<Vec<u8>>| -> Option<String> {
        let b = rd(to_off(rva)?, 128)?;
        let end = b.iter().position(|&c| c == 0)?;
        Some(String::from_utf8_lossy(&b[..end]).to_lowercase())
    };
    for (rva, size, name_off) in [(imp_rva, 20usize, 12usize), (dly_rva, 32, 4)] {
        if rva == 0 {
            continue;
        }
        let Some(base) = to_off(rva) else { continue };
        for i in 0..512u64 {
            let Some(d) = rd(base + i * size as u64, size) else { break };
            if d.iter().all(|&b| b == 0) {
                break;
            }
            if let Some(n) = read_name(u32_at(&d, name_off), &mut rd) {
                out.push(n);
            }
        }
    }
    out
}

/// DLL file names (lower case) in the game's install folder tree, bounded so it stays cheap.
pub fn folder_dlls(exe: &Path) -> Vec<String> {
    let mut root = exe.parent().map(Path::to_path_buf).unwrap_or_default();
    // Unreal/Unity layouts keep the exe in Binaries\Win64; plugins live higher up.
    for _ in 0..3 {
        let name = root.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
        if ["win64", "binaries", "x64", "bin", "bin64"].contains(&name.as_str()) {
            if let Some(p) = root.parent() {
                root = p.to_path_buf();
                continue;
            }
        }
        break;
    }
    let mut out = Vec::new();
    let mut stack = vec![(root, 0)];
    let mut seen = 0;
    while let Some((dir, depth)) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            seen += 1;
            if seen > 30000 {
                return out;
            }
            let Ok(ft) = e.file_type() else { continue };
            let name = e.file_name().to_string_lossy().to_lowercase();
            if ft.is_dir() && depth < 5 {
                stack.push((e.path(), depth + 1));
            } else if ft.is_file() && name.ends_with(".dll") {
                out.push(name);
            }
        }
    }
    out
}

/// Total CPU time (100 ns units) and private memory of a process, using only the
/// limited-information right that Task Manager uses.
pub fn process_usage(pid: u32) -> Option<(u64, u64)> {
    use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX};
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let (mut c, mut e, mut k, mut u): (FILETIME, FILETIME, FILETIME, FILETIME) = std::mem::zeroed();
        let ok = GetProcessTimes(h, &mut c, &mut e, &mut k, &mut u);
        let mut mc: PROCESS_MEMORY_COUNTERS_EX = std::mem::zeroed();
        mc.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
        let okm = K32GetProcessMemoryInfo(h, &mut mc as *mut _ as *mut _, mc.cb);
        CloseHandle(h);
        if ok == 0 {
            return None;
        }
        let t = |f: FILETIME| ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64;
        Some((t(k) + t(u), if okm != 0 { mc.WorkingSetSize as u64 } else { 0 }))
    }
}

/// FileDescription (else ProductName) from the exe's version resource.
pub fn file_description(path: &Path) -> Option<String> {
    unsafe {
        let p = wide(&path.to_string_lossy());
        let size = GetFileVersionInfoSizeW(p.as_ptr(), std::ptr::null_mut());
        if size == 0 {
            return None;
        }
        let mut data = vec![0u8; size as usize];
        if GetFileVersionInfoW(p.as_ptr(), 0, size, data.as_mut_ptr() as *mut c_void) == 0 {
            return None;
        }
        let mut ptr: *mut c_void = std::ptr::null_mut();
        let mut len = 0u32;
        let q = wide("\\VarFileInfo\\Translation");
        let mut langs: Vec<String> = Vec::new();
        if VerQueryValueW(data.as_ptr() as *const c_void, q.as_ptr(), &mut ptr, &mut len) != 0 && len >= 4 {
            let pair = std::slice::from_raw_parts(ptr as *const u16, (len / 2) as usize);
            for c in pair.chunks(2) {
                if c.len() == 2 {
                    langs.push(format!("{:04x}{:04x}", c[0], c[1]));
                }
            }
        }
        langs.push("040904b0".into());
        langs.push("040904e4".into());
        for key in ["FileDescription", "ProductName"] {
            for l in &langs {
                let q = wide(&format!("\\StringFileInfo\\{l}\\{key}"));
                if VerQueryValueW(data.as_ptr() as *const c_void, q.as_ptr(), &mut ptr, &mut len) != 0 && len > 1 {
                    let s = from_wide(std::slice::from_raw_parts(ptr as *const u16, len as usize));
                    let s = s.trim().to_string();
                    if !s.is_empty() {
                        return Some(s);
                    }
                }
            }
        }
        None
    }
}

/// The exe's largest icon as straight RGBA.
pub fn exe_icon_rgba(path: &Path, size: i32) -> Option<(usize, usize, Vec<u8>)> {
    unsafe {
        let p = wide(&path.to_string_lossy());
        let mut hicon: HICON = std::ptr::null_mut();
        let mut id = 0u32;
        let n = PrivateExtractIconsW(p.as_ptr(), 0, size, size, &mut hicon, &mut id, 1, 0);
        if n == 0 || n == u32::MAX || hicon.is_null() {
            return None;
        }
        let res = icon_to_rgba(hicon);
        DestroyIcon(hicon);
        res
    }
}

unsafe fn icon_to_rgba(hicon: HICON) -> Option<(usize, usize, Vec<u8>)> {
    unsafe {
        let mut ii: ICONINFO = std::mem::zeroed();
        if GetIconInfo(hicon, &mut ii) == 0 {
            return None;
        }
        let cleanup = |ii: &ICONINFO| {
            if !ii.hbmColor.is_null() {
                DeleteObject(ii.hbmColor);
            }
            if !ii.hbmMask.is_null() {
                DeleteObject(ii.hbmMask);
            }
        };
        if ii.hbmColor.is_null() {
            cleanup(&ii);
            return None;
        }
        let mut bm: BITMAP = std::mem::zeroed();
        GetObjectW(ii.hbmColor, std::mem::size_of::<BITMAP>() as i32, &mut bm as *mut _ as *mut c_void);
        let (w, h) = (bm.bmWidth, bm.bmHeight);
        if w <= 0 || h <= 0 {
            cleanup(&ii);
            return None;
        }
        let mut bi: BITMAPINFO = std::mem::zeroed();
        bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bi.bmiHeader.biWidth = w;
        bi.bmiHeader.biHeight = -h;
        bi.bmiHeader.biPlanes = 1;
        bi.bmiHeader.biBitCount = 32;
        bi.bmiHeader.biCompression = BI_RGB as u32;
        let mut px = vec![0u8; (w * h * 4) as usize];
        let dc = GetDC(std::ptr::null_mut());
        let got = GetDIBits(dc, ii.hbmColor, 0, h as u32, px.as_mut_ptr() as *mut c_void, &mut bi, DIB_RGB_COLORS);
        let mut mask = vec![0u8; (w * h * 4) as usize];
        let got_mask = !ii.hbmMask.is_null()
            && GetDIBits(dc, ii.hbmMask, 0, h as u32, mask.as_mut_ptr() as *mut c_void, &mut bi, DIB_RGB_COLORS) != 0;
        ReleaseDC(std::ptr::null_mut(), dc);
        cleanup(&ii);
        if got == 0 {
            return None;
        }
        let has_alpha = px.chunks(4).any(|c| c[3] != 0);
        for (i, c) in px.chunks_mut(4).enumerate() {
            c.swap(0, 2); // BGRA -> RGBA
            if !has_alpha {
                let transparent = got_mask && mask[i * 4] != 0;
                c[3] = if transparent { 0 } else { 255 };
            }
        }
        Some((w as usize, h as usize, px))
    }
}

pub struct Power {
    pub on_ac: bool,
    pub battery: Option<u8>,
}

pub fn power() -> Power {
    unsafe {
        let mut s: SYSTEM_POWER_STATUS = std::mem::zeroed();
        GetSystemPowerStatus(&mut s);
        Power {
            on_ac: s.ACLineStatus == 1,
            battery: (s.BatteryLifePercent != 255).then_some(s.BatteryLifePercent),
        }
    }
}

/// A live DWM thumbnail of another window drawn inside ours. Costs the game nothing extra:
/// the compositor reuses the surface it already has.
pub struct Thumbnail {
    handle: isize,
    pub source: isize,
    last_dest: Option<Rect>,
}

impl Thumbnail {
    pub fn new(dest: HWND, source: HWND) -> Option<Self> {
        unsafe {
            let mut h: isize = 0;
            let hr = DwmRegisterThumbnail(dest, source, &mut h);
            (hr >= 0).then_some(Thumbnail { handle: h, source: source as isize, last_dest: None })
        }
    }

    pub fn source_size(&self) -> Option<(i32, i32)> {
        unsafe {
            let mut s: SIZE = std::mem::zeroed();
            (DwmQueryThumbnailSourceSize(self.handle, &mut s) >= 0 && s.cx > 0 && s.cy > 0).then_some((s.cx, s.cy))
        }
    }

    /// `area` is in physical pixels of our client area; the image is letterboxed inside it.
    pub fn update(&mut self, area: Rect) -> Option<Rect> {
        let (sw, sh) = self.source_size()?;
        let scale = (area.w() as f32 / sw as f32).min(area.h() as f32 / sh as f32);
        let (w, h) = ((sw as f32 * scale) as i32, (sh as f32 * scale) as i32);
        let left = area.left + (area.w() - w) / 2;
        let top = area.top + (area.h() - h) / 2;
        let dest = Rect { left, top, right: left + w, bottom: top + h };
        if self.last_dest != Some(dest) {
            unsafe {
                let mut p: DWM_THUMBNAIL_PROPERTIES = std::mem::zeroed();
                p.dwFlags = DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE | DWM_TNP_OPACITY | DWM_TNP_SOURCECLIENTAREAONLY;
                p.rcDestination = RECT { left: dest.left, top: dest.top, right: dest.right, bottom: dest.bottom };
                p.fVisible = 1;
                p.opacity = 255;
                p.fSourceClientAreaOnly = 1;
                DwmUpdateThumbnailProperties(self.handle, &p);
            }
            self.last_dest = Some(dest);
        }
        Some(dest)
    }
}

impl Drop for Thumbnail {
    fn drop(&mut self) {
        unsafe {
            DwmUnregisterThumbnail(self.handle);
        }
    }
}

/// Named mutex so only one watcher runs. Returns false if another instance already holds it.
pub fn single_instance(name: &str) -> bool {
    unsafe {
        let n = wide(name);
        let h = windows_sys::Win32::System::Threading::CreateMutexW(std::ptr::null(), 1, n.as_ptr());
        !h.is_null() && GetLastError() != ERROR_ALREADY_EXISTS
    }
}

/// Like `single_instance`, but safe to retry: when another process holds the name, the handle
/// is closed again so the name frees up once that process exits.
pub fn try_lock(name: &str) -> bool {
    unsafe {
        let n = wide(name);
        let h = windows_sys::Win32::System::Threading::CreateMutexW(std::ptr::null(), 1, n.as_ptr());
        if h.is_null() {
            return false;
        }
        if GetLastError() == ERROR_ALREADY_EXISTS {
            CloseHandle(h);
            return false;
        }
        true
    }
}

/// Ends a trace session by name; nothing happens if there is none.
pub fn stop_trace(name: &str) {
    use windows_sys::Win32::System::Diagnostics::Etw::*;
    const NAMES: usize = 2 * 1024 * 2; // room for the session's and its log file's name
    let size = size_of::<EVENT_TRACE_PROPERTIES>() + NAMES;
    let mut buf = vec![0u64; size.div_ceil(8)];
    let p = buf.as_mut_ptr().cast::<EVENT_TRACE_PROPERTIES>();
    unsafe {
        (*p).Wnode.BufferSize = size as u32;
        (*p).LoggerNameOffset = size_of::<EVENT_TRACE_PROPERTIES>() as u32;
        (*p).LogFileNameOffset = (size_of::<EVENT_TRACE_PROPERTIES>() + NAMES / 2) as u32;
        ControlTraceW(std::mem::zeroed(), wide(name).as_ptr(), p, EVENT_TRACE_CONTROL_STOP);
    }
}

/// Whether some process holds the named mutex (for example the dashboard's).
pub fn mutex_exists(name: &str) -> bool {
    unsafe {
        let n = wide(name);
        let h = windows_sys::Win32::System::Threading::OpenMutexW(SYNCHRONIZE, 0, n.as_ptr());
        if h.is_null() {
            return false;
        }
        CloseHandle(h);
        true
    }
}

/// An outbound named pipe that FFmpeg reads as an input.
pub struct Pipe(HANDLE);
unsafe impl Send for Pipe {}

impl Pipe {
    pub fn create(name: &str, buffer: u32) -> Option<Pipe> {
        use windows_sys::Win32::System::Pipes::*;
        let n = wide(name);
        let h = unsafe { CreateNamedPipeW(n.as_ptr(), PIPE_ACCESS_OUTBOUND, PIPE_TYPE_BYTE | PIPE_WAIT, 1, buffer, 0, 0, std::ptr::null()) };
        (h != INVALID_HANDLE_VALUE).then_some(Pipe(h))
    }
    /// Wait until the reader opens the pipe.
    pub fn connect(&self) {
        unsafe { windows_sys::Win32::System::Pipes::ConnectNamedPipe(self.0, std::ptr::null_mut()) };
    }
    /// False once the reader has closed the pipe.
    pub fn write(&self, mut bytes: &[u8]) -> bool {
        while !bytes.is_empty() {
            let mut done = 0u32;
            let n = bytes.len().min(1 << 20) as u32;
            if unsafe { WriteFile(self.0, bytes.as_ptr(), n, &mut done, std::ptr::null_mut()) } == 0 || done == 0 {
                return false;
            }
            bytes = &bytes[done as usize..];
        }
        true
    }
}

impl Drop for Pipe {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

/// Ask a process's main window to close (WM_CLOSE), so it can finish what it is writing.
pub fn request_close(pid: u32) -> bool {
    // By title first: with only the overlay showing, the main window is tiny and off screen,
    // and the largest window would be an overlay.
    let titled = find_window(crate::ui::TITLE);
    let mut owner = 0u32;
    unsafe { GetWindowThreadProcessId(titled, &mut owner) };
    let h = if !titled.is_null() && owner == pid { Some(titled) } else { main_window(pid) };
    match h {
        Some(h) => unsafe { PostMessageW(h, WM_CLOSE, 0, 0) != 0 },
        None => false,
    }
}

/// Tie a child process (PresentMon) to this one: when we exit, even by being killed, Windows
/// closes our job handle and ends the child with it, so no PresentMon is left running.
pub fn tie_child_to_us(child: &std::process::Child) {
    use std::os::windows::io::AsRawHandle;
    use std::sync::OnceLock;
    use windows_sys::Win32::System::JobObjects::*;
    static JOB: OnceLock<usize> = OnceLock::new();
    let job = *JOB.get_or_init(|| unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if job.is_null() {
            return 0;
        }
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            &info as *const _ as *const c_void,
            std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        );
        job as usize
    });
    if job != 0 {
        unsafe {
            AssignProcessToJobObject(job as HANDLE, child.as_raw_handle() as HANDLE);
        }
    }
}
