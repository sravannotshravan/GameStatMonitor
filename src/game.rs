//! Finding the running game and reading what it uses (graphics API, upscaler, frame generation).

use std::path::PathBuf;

use crate::sources::RtssApp;
use crate::win;

const NOT_GAMES: &[&str] = &[
    "gamestatmonitor.exe", "explorer.exe", "dwm.exe", "chrome.exe", "msedge.exe", "msedgewebview2.exe",
    "firefox.exe", "opera.exe", "opera_gx.exe", "brave.exe", "vivaldi.exe", "arc.exe", "claude.exe", "code.exe",
    "cursor.exe", "discord.exe", "steam.exe", "steamwebhelper.exe", "epicgameslauncher.exe",
    "epicwebhelper.exe", "eadesktop.exe", "upc.exe", "battle.net.exe", "galaxyclient.exe", "nvidia app.exe",
    "nvcontainer.exe", "nvidia overlay.exe", "msiafterburner.exe", "rtss.exe", "obs64.exe", "vlc.exe",
    "mpv.exe", "spotify.exe", "applicationframehost.exe", "textinputhost.exe", "searchhost.exe",
    "startmenuexperiencehost.exe", "shellexperiencehost.exe", "lockapp.exe", "ms-teams.exe", "teams.exe",
    "slack.exe", "zoom.exe", "windowsterminal.exe", "powershell.exe", "pwsh.exe", "cmd.exe",
    "radeonsoftware.exe", "amdrsserv.exe", "frameview_x64.exe", "armourycrate.exe", "glidex.exe",
    "whatsapp.exe", "telegram.exe", "notepad.exe", "photos.exe", "mspaint.exe", "lossless scaling.exe",
    "nearby_share.exe", "nearby_share_launcher.exe", "wallpaper32.exe", "wallpaper64.exe", "webwallpaper32.exe",
    "losslessscaling.exe", "devenv.exe", "rider64.exe", "idea64.exe", "blender.exe", "unity.exe",
];

const API_DLLS: &[&str] = &["d3d12.dll", "d3d11.dll", "d3d9.dll", "vulkan-1.dll", "opengl32.dll", "d3d10.dll", "d3d8.dll"];

fn is_excluded(path: &std::path::Path) -> bool {
    let name = path.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    let p = path.to_string_lossy().to_lowercase();
    NOT_GAMES.contains(&name.as_str())
        || p.starts_with(r"c:\windows\")
        || p.contains(r"\windowsapps\microsoft.")
        || name.contains("launcher")
        || name.contains("crashreport")
        || name.contains("setup")
        || name.contains("installer")
}

/// Graphics layers a game can import instead of d3d12/dxgi directly. NVIDIA Streamline's
/// interposer re-exports the D3D12 and DXGI entry points (Cyberpunk 2077 does this), and the
/// FidelityFX and XeSS runtimes are only ever loaded by 3D renderers.
const LAYER_DLLS: &[&str] = &[
    "sl.interposer.dll",
    "amd_fidelityfx_loader_dx12.dll",
    "amd_fidelityfx_dx12.dll",
    "amd_fidelityfx_vk.dll",
    "libxess.dll",
    "libxess_dx11.dll",
];

/// The exe's imports plus those of the DLLs it imports from its own folder (one level).
/// Engines such as Unity ship a stub exe that only imports `UnityPlayer.dll`, and that DLL is
/// what imports Direct3D. Read from the files, never from the running process.
fn effective_imports(exe: &std::path::Path) -> Vec<String> {
    let mut all = win::pe_imports(exe);
    let Some(dir) = exe.parent() else { return all };
    let local: Vec<std::path::PathBuf> = all.iter().map(|m| dir.join(m)).filter(|p| p.is_file()).take(8).collect();
    for dll in local {
        for m in win::pe_imports(&dll) {
            if !all.contains(&m) {
                all.push(m);
            }
        }
    }
    all
}

/// Does the exe (or an engine DLL beside it) import a 3D API or a graphics layer that wraps one?
fn uses_3d(exe: &std::path::Path) -> bool {
    effective_imports(exe)
        .iter()
        .any(|m| API_DLLS.contains(&m.as_str()) || LAYER_DLLS.contains(&m.as_str()) || m == "dxgi.dll")
}

/// Pick the game. RTSS knows which processes render 3D, so prefer it; otherwise take the
/// foreground fullscreen window of a process that loaded a 3D API.
pub fn detect(rtss: Option<&[RtssApp]>) -> Option<u32> {
    let me = std::process::id();
    let fg = win::foreground_pid();
    if let Some(apps) = rtss {
        let mut best: Option<(i32, u32)> = None;
        for a in apps {
            if a.pid == me || a.fps <= 0.5 || !win::process_alive(a.pid) {
                continue;
            }
            let Some(path) = win::process_path(a.pid) else { continue };
            if is_excluded(&path) {
                continue;
            }
            // RTSS lists everything that draws with the GPU, so this still has to look like a game.
            let hwnd = win::main_window(a.pid);
            let full = hwnd.is_some_and(win::covers_monitor);
            let front = Some(a.pid) == fg;
            if !looks_like_game(&path, hwnd, full, front) {
                continue;
            }
            let score = 1 + front as i32 * 2 + full as i32;
            if best.is_none_or(|(s, _)| score > s) {
                best = Some((score, a.pid));
            }
        }
        if let Some((_, pid)) = best {
            return Some(pid);
        }
    }
    let pid = fg?;
    if pid == me {
        return None;
    }
    let path = win::process_path(pid)?;
    if is_excluded(&path) {
        return None;
    }
    let hwnd = win::main_window(pid)?;
    // Fullscreen, or maximized windowed (taskbar visible).
    let full = win::covers_monitor(hwnd);
    let big = full || win::fills_work_area(hwnd);
    (big && looks_like_game(&path, Some(hwnd), full, true) && (uses_3d(&path) || java_game(&path, hwnd))).then_some(pid)
}

fn looks_like_game(exe: &std::path::Path, hwnd: Option<windows_sys::Win32::Foundation::HWND>, full: bool, front: bool) -> bool {
    let kind = if in_game_library(exe) {
        Kind::Library
    } else if app_toolkit(exe) {
        Kind::DesktopApp
    } else if browser_shell(exe) {
        Kind::Browser
    } else {
        Kind::Unknown
    };
    // Reading the exe's imports is the slow part, so only when it decides something.
    judge(kind, full, front, || uses_3d(exe) || hwnd.is_some_and(|h| java_game(exe, h)))
}

/// What an exe's folder says about it.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    /// Installed by a game store.
    Library,
    /// Made with a toolkit for ordinary apps.
    DesktopApp,
    /// Chromium inside, as in Electron apps, though a few games are made that way too.
    Browser,
    Unknown,
}

/// A window drawn with the GPU is a game if a store put it there, or if it fills the screen, or
/// if it is the 3D window in front. Many ordinary apps draw with the GPU as well.
fn judge(kind: Kind, full: bool, front: bool, uses_3d: impl FnOnce() -> bool) -> bool {
    match kind {
        Kind::Library => true,
        Kind::DesktopApp => false,
        Kind::Browser => full,
        Kind::Unknown => full || (front && uses_3d()),
    }
}

fn in_game_library(exe: &std::path::Path) -> bool {
    let p = exe.to_string_lossy().to_lowercase();
    [r"\steamapps\common\", r"\epic games\", r"\xboxgames\", r"\gog galaxy\games\", r"\gog games\", r"\ea games\", r"\ubisoft game launcher\games\", r"\riot games\"]
        .iter()
        .any(|d| p.contains(d))
}

/// Flutter and WinUI apps, such as Quick Share, draw with Direct3D but aren't games.
fn app_toolkit(exe: &std::path::Path) -> bool {
    let Some(dir) = exe.parent() else { return false };
    ["flutter_windows.dll", "Microsoft.UI.Xaml.dll", "Microsoft.WindowsAppRuntime.dll"].iter().any(|f| dir.join(f).is_file())
}

/// Electron, CEF and Chromium apps ship these next to their exe.
fn browser_shell(exe: &std::path::Path) -> bool {
    let Some(dir) = exe.parent() else { return false };
    ["resources.pak", "chrome_100_percent.pak", "libcef.dll", "icudtl.dat", "v8_context_snapshot.bin"]
        .iter()
        .any(|f| dir.join(f).is_file())
}

fn is_java(exe: &std::path::Path) -> bool {
    let name = exe.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    name == "javaw.exe" || name == "java.exe"
}

/// Java games load OpenGL or Vulkan at run time (LWJGL), so the JVM's files show no 3D API.
/// Recognise Minecraft: Java Edition by its window title instead.
fn java_game(exe: &std::path::Path, hwnd: windows_sys::Win32::Foundation::HWND) -> bool {
    is_java(exe) && {
        let t = win::window_title(hwnd);
        t.starts_with("Minecraft") && !t.contains("Launcher")
    }
}

/// Minecraft logs its renderer at start-up, e.g. "Using graphics backend Vulkan, using drivers: ...".
fn minecraft_api() -> Option<String> {
    let log = std::path::PathBuf::from(std::env::var_os("APPDATA")?).join(r".minecraft\logs\latest.log");
    let text = std::fs::read_to_string(log).ok()?;
    let line = text.lines().find(|l| l.contains("Using graphics backend"))?;
    let backend = line.split("Using graphics backend").nth(1)?.trim().split([',', ' ']).next()?.to_string();
    (!backend.is_empty()).then_some(backend)
}

/// The Minecraft Launcher's exe carries the Minecraft icon; javaw.exe only has Java's.
fn minecraft_icon_exe() -> Option<PathBuf> {
    [
        r"C:\XboxGames\Minecraft Launcher\Content\Minecraft.exe",
        r"C:\Program Files (x86)\Minecraft Launcher\MinecraftLauncher.exe",
    ]
    .iter()
    .map(PathBuf::from)
    .find(|p| p.is_file())
}

#[derive(Clone, Default, Debug)]
pub struct Features {
    pub api: Option<String>,
    pub upscalers: Vec<&'static str>,
    /// Frame generation shipped with the game (its DLLs are in the install folder).
    pub frame_gen: Vec<&'static str>,
    pub reflex: bool,
    /// A mod that unlocks DLSS Multi Frame Generation on cards without it (e.g. RenoDX MFG Unlock).
    pub mfg_unlock: bool,
    /// A kernel anti-cheat ships with the game (found by its files in or above the install folder).
    pub anticheat: Option<&'static str>,
    pub scanned: bool,
}

/// Anti-cheat names by a file or folder name they ship with.
const ANTICHEATS: [(&str, &str); 9] = [
    ("easyanticheat", "Easy Anti-Cheat"),
    ("battleye", "BattlEye"),
    ("eaanticheat", "EA Javelin"),
    ("start_protected_game", "Easy Anti-Cheat"),
    ("gameguard", "nProtect GameGuard"),
    ("xigncode", "XIGNCODE3"),
    ("equ8", "EQU8"),
    ("mhyprot", "mhyprot"),
    ("vgc", "Riot Vanguard"),
];

/// Look for anti-cheat files in the exe's folder and up to three folders above it.
fn anticheat(dir: &std::path::Path) -> Option<&'static str> {
    if dir.to_string_lossy().to_lowercase().contains("riot games") {
        return Some("Riot Vanguard");
    }
    let mut d = Some(dir);
    for _ in 0..4 {
        let here = d?;
        if let Ok(rd) = std::fs::read_dir(here) {
            for e in rd.flatten().take(500) {
                let n = e.file_name().to_string_lossy().to_lowercase();
                let stem = n.split('.').next().unwrap_or("");
                if let Some((_, name)) = ANTICHEATS.iter().find(|(k, _)| if *k == "vgc" { stem == "vgc" } else { n.contains(k) }) {
                    return Some(name);
                }
            }
        }
        d = here.parent();
    }
    None
}

/// Everything here comes from files on disk: the exe's import table and the DLLs in the
/// install folder. Nothing opens, reads or hooks the game process.
pub fn scan(exe: &std::path::Path) -> Features {
    if is_java(exe) {
        // The JVM folder says nothing about the game; Minecraft's log names its renderer.
        return Features { api: minecraft_api().or(Some("OpenGL".into())), scanned: true, ..Default::default() };
    }
    let imports = effective_imports(exe);
    let dlls = win::folder_dlls(exe);
    let dir = exe.parent().map(|p| p.to_path_buf()).unwrap_or_default();
    let imp = |n: &str| imports.iter().any(|m| m == n);
    let has = |n: &str| dlls.iter().any(|m| m == n);
    let has_like = |n: &str| dlls.iter().any(|m| m.contains(n));
    let local = |n: &str| dir.join(n).is_file();
    let mut f = Features { scanned: true, anticheat: anticheat(&dir), ..Default::default() };

    let dxvk = has("dxvk_config.dll") || ((local("d3d9.dll") || local("d3d11.dll") || local("dxgi.dll") || local("d3d8.dll")) && !has("reshade64.dll"));
    f.api = if imp("d3d12.dll") && (has("vkd3d-proton.dll") || local("d3d12.dll")) {
        Some("Vulkan (VKD3D)".into())
    } else if imp("d3d12.dll")
        || has("d3d12core.dll")
        || imp("amd_fidelityfx_loader_dx12.dll")
        || imp("amd_fidelityfx_dx12.dll")
        || (imp("sl.interposer.dll") && (has_like("dx12") || has("sl.dlss_g.dll")))
    {
        Some("DirectX 12".into())
    } else if imp("vulkan-1.dll") {
        Some("Vulkan".into())
    } else if dxvk && imp("d3d9.dll") {
        Some("Vulkan (DXVK from DX9)".into())
    } else if dxvk && (imp("d3d11.dll") || imp("dxgi.dll")) {
        Some("Vulkan (DXVK from DX11)".into())
    } else if imp("d3d11.dll") {
        Some("DirectX 11".into())
    } else if imp("d3d10.dll") || imp("d3d10_1.dll") {
        Some("DirectX 10".into())
    } else if imp("d3d9.dll") {
        Some("DirectX 9".into())
    } else if imp("d3d8.dll") {
        Some("DirectX 8".into())
    } else if imp("opengl32.dll") {
        Some("OpenGL".into())
    } else if imp("sl.interposer.dll") {
        Some("DirectX (Streamline)".into())
    } else {
        None
    };

    if imp("unityplayer.dll") {
        if let Some(api) = unity_api(exe) {
            f.api = Some(api);
        }
    }

    if has("nvngx_dlss.dll") || has("sl.dlss.dll") {
        f.upscalers.push("DLSS");
    }
    if has("nvngx_dlssd.dll") || has("sl.dlss_d.dll") {
        f.upscalers.push("DLSS RR");
    }
    if has_like("ffx_fsr") || has_like("amd_fidelityfx") || has_like("ffx_upscal") {
        f.upscalers.push("FSR");
    }
    if has("libxess.dll") || has_like("libxess_dx11") {
        f.upscalers.push("XeSS");
    }
    if has("nvngx_dlssg.dll") || has("sl.dlss_g.dll") {
        f.frame_gen.push("DLSS FG");
    }
    if has_like("ffx_frameinterpolation") || has_like("framegeneration") || has_like("ffx_fsr3") {
        f.frame_gen.push("FSR FG");
    }
    if has("libxess_fg.dll") {
        f.frame_gen.push("XeSS FG");
    }
    if has_like("dlssg_to_fsr3") {
        f.frame_gen.push("FSR FG mod");
    }
    f.reflex = has("sl.reflex.dll") || has("nvlowlatencyvk.dll") || has("sl.pcl.dll");
    f.mfg_unlock = std::fs::read_dir(&dir).ok().is_some_and(|rd| {
        rd.flatten().any(|e| {
            let n = e.file_name().to_string_lossy().to_lowercase();
            n.contains("mfgunlock") || n.contains("mfg_unlock") || n.contains("mfg-unlock")
        })
    });
    f
}

/// Lossless Scaling runs as its own app, so its frame generation is visible from the process list.
pub fn lossless_scaling_running() -> bool {
    win::process_list().iter().any(|(_, n)| {
        let n = n.to_lowercase();
        n == "lossless scaling.exe" || n == "losslessscaling.exe"
    })
}

#[derive(Clone)]
pub struct GameInfo {
    pub pid: u32,
    pub exe: PathBuf,
    pub exe_name: String,
    pub title: String,
    /// Where to take the game's icon from (the exe, unless that is a generic host like Java).
    pub icon_exe: PathBuf,
}

pub fn info(pid: u32) -> Option<GameInfo> {
    let exe = win::process_path(pid)?;
    let exe_name = exe.file_name()?.to_string_lossy().into_owned();
    if is_java(&exe) {
        let title = win::main_window(pid).map(win::window_title).filter(|t| !t.is_empty()).unwrap_or_else(|| "Java game".into());
        let icon_exe = minecraft_icon_exe().filter(|_| title.starts_with("Minecraft")).unwrap_or_else(|| exe.clone());
        return Some(GameInfo { pid, exe, exe_name, title, icon_exe });
    }
    let title = win::file_description(&exe)
        .filter(|d| d.len() > 2 && !d.to_lowercase().contains("launcher"))
        .unwrap_or_else(|| exe.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default());
    Some(GameInfo { pid, icon_exe: exe.clone(), exe, exe_name, title })
}

/// Unity loads its graphics API at run time, so the files don't show it; Unity writes it to
/// `%USERPROFILE%\AppData\LocalLow\<company>\<product>\Player.log` at every launch
/// (e.g. "Version:  Direct3D 11.0 [level 11.1]"). Only that file is read.
fn unity_api(exe: &std::path::Path) -> Option<String> {
    let product = exe.file_stem()?.to_string_lossy().to_string();
    let low = std::path::PathBuf::from(std::env::var_os("USERPROFILE")?).join(r"AppData\LocalLow");
    for company in std::fs::read_dir(low).ok()?.flatten() {
        let log = company.path().join(&product).join("Player.log");
        let Ok(f) = std::fs::File::open(&log) else { continue };
        use std::io::Read;
        let mut head = String::new();
        f.take(64 * 1024).read_to_string(&mut head).ok();
        for line in head.lines() {
            let l = line.trim();
            if l.starts_with("Version:") && l.contains("Direct3D 12") {
                return Some("DirectX 12".into());
            }
            if l.starts_with("Version:") && l.contains("Direct3D 11") {
                return Some("DirectX 11".into());
            }
            if l.starts_with("Version:") && l.contains("OpenGL") {
                return Some("OpenGL".into());
            }
            if l.contains("Vulkan API version in use") || l.starts_with("Vulkan:") {
                return Some("Vulkan".into());
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordinary_apps_are_not_games() {
        let on = || true;
        assert!(!judge(Kind::DesktopApp, true, true, on)); // Quick Share, even maximised
        assert!(!judge(Kind::Browser, false, true, on)); // an Electron app in front
        assert!(judge(Kind::Browser, true, false, on));
        assert!(!judge(Kind::Unknown, false, false, on)); // some app in the background
        assert!(!judge(Kind::Unknown, false, true, || false));
        assert!(judge(Kind::Unknown, false, true, on)); // a windowed game
        assert!(judge(Kind::Unknown, true, false, || false)); // protected exes hide their imports
        assert!(judge(Kind::Library, false, false, || false));
        let p = std::path::Path::new;
        assert!(in_game_library(p(r"D:\SteamLibrary\steamapps\common\Need for Speed Heat\NeedForSpeedHeat.exe")));
        assert!(!in_game_library(p(r"C:\Program Files\Google\NearbyShare\nearby_share.exe")));
        assert!(is_excluded(p(r"C:\Program Files\Google\NearbyShare\nearby_share.exe")));
    }
}
