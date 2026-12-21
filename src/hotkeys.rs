//! Global hotkeys through `RegisterHotKey`: Windows tells us when the key is pressed. No
//! keyboard hook, nothing installed into other processes, and the game still gets the key.

use eframe::egui;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use windows_sys::Win32::UI::Input::KeyboardAndMouse::{RegisterHotKey, UnregisterHotKey};
use windows_sys::Win32::UI::WindowsAndMessaging::{GetMessageW, PeekMessageW, PostThreadMessageW, MSG, PM_NOREMOVE, WM_APP, WM_HOTKEY};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    ToggleOverlay,
    ToggleController,
    Benchmark,
    Record,
}

const ACTIONS: [Action; 4] = [Action::ToggleOverlay, Action::ToggleController, Action::Benchmark, Action::Record];

/// Parse "Ctrl+Shift+O", "F10", "Scroll Lock" and the like into (modifiers, virtual key).
pub fn parse(s: &str) -> Option<(u32, u32)> {
    const ALT: u32 = 0x1;
    const CTRL: u32 = 0x2;
    const SHIFT: u32 = 0x4;
    const WIN: u32 = 0x8;
    let mut mods = 0;
    let mut key: Option<u32> = None;
    for part in s.split('+').map(|p| p.trim()) {
        let p = part.to_ascii_lowercase();
        match p.as_str() {
            "ctrl" | "control" => mods |= CTRL,
            "alt" => mods |= ALT,
            "shift" => mods |= SHIFT,
            "win" => mods |= WIN,
            _ => {
                key = Some(match p.as_str() {
                    "scroll lock" | "scrolllock" => 0x91,
                    "pause" => 0x13,
                    "insert" => 0x2D,
                    "delete" => 0x2E,
                    "home" => 0x24,
                    "end" => 0x23,
                    "page up" | "pageup" => 0x21,
                    "page down" | "pagedown" => 0x22,
                    _ if p.len() == 1 && p.chars().all(|c| c.is_ascii_alphanumeric()) => p.to_ascii_uppercase().as_bytes()[0] as u32,
                    _ if p.starts_with('f') => match p[1..].parse::<u32>() {
                        Ok(n @ 1..=24) => 0x70 + n - 1,
                        _ => return None,
                    },
                    _ => return None,
                })
            }
        }
    }
    key.map(|k| (mods, k))
}

pub struct Hotkeys {
    pending: Arc<Mutex<Vec<Action>>>,
    wanted: Arc<Mutex<[String; 4]>>,
    /// Whether each hotkey is registered (false: taken by another app or invalid).
    pub ok: Arc<Mutex<[bool; 4]>>,
    thread: Arc<AtomicU32>,
}

impl Hotkeys {
    pub fn spawn(ctx: egui::Context, keys: [String; 4]) -> Self {
        let h = Hotkeys {
            pending: Arc::new(Mutex::new(Vec::new())),
            wanted: Arc::new(Mutex::new(keys)),
            ok: Arc::new(Mutex::new([false; 4])),
            thread: Arc::new(AtomicU32::new(0)),
        };
        let (pending, wanted, ok, tid) = (h.pending.clone(), h.wanted.clone(), h.ok.clone(), h.thread.clone());
        std::thread::spawn(move || unsafe {
            let mut msg: MSG = std::mem::zeroed();
            // Create this thread's message queue before anyone posts to it.
            PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_NOREMOVE);
            tid.store(windows_sys::Win32::System::Threading::GetCurrentThreadId(), Ordering::Release);
            let register = || {
                let keys = wanted.lock().unwrap().clone();
                let mut st = [false; 4];
                for (i, k) in keys.iter().enumerate() {
                    UnregisterHotKey(std::ptr::null_mut(), i as i32 + 1);
                    if let Some((mods, vk)) = parse(k) {
                        // MOD_NOREPEAT: holding the key fires once.
                        st[i] = RegisterHotKey(std::ptr::null_mut(), i as i32 + 1, mods | 0x4000, vk) != 0;
                    }
                }
                *ok.lock().unwrap() = st;
            };
            register();
            while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                if msg.message == WM_HOTKEY {
                    if let Some(a) = ACTIONS.get((msg.wParam as usize).wrapping_sub(1)) {
                        pending.lock().unwrap().push(*a);
                        ctx.request_repaint();
                    }
                } else if msg.message == WM_APP {
                    register();
                }
            }
        });
        h
    }

    /// Use new key choices; re-registered on the hotkey thread.
    pub fn set(&self, keys: [String; 4]) {
        if *self.wanted.lock().unwrap() == keys {
            return;
        }
        *self.wanted.lock().unwrap() = keys;
        let tid = self.thread.load(Ordering::Acquire);
        if tid != 0 {
            unsafe { PostThreadMessageW(tid, WM_APP, 0, 0) };
        }
    }

    pub fn take(&self) -> Vec<Action> {
        std::mem::take(&mut *self.pending.lock().unwrap())
    }
}

#[cfg(test)]
mod tests {
    use super::parse;

    #[test]
    fn parses_hotkeys() {
        assert_eq!(parse("Ctrl+Shift+O"), Some((0x2 | 0x4, b'O' as u32)));
        assert_eq!(parse("F10"), Some((0, 0x79)));
        assert_eq!(parse("Ctrl+Alt+F12"), Some((0x2 | 0x1, 0x7B)));
        assert_eq!(parse("Scroll Lock"), Some((0, 0x91)));
        assert_eq!(parse("ctrl+shift+b"), Some((0x6, b'B' as u32)));
        assert_eq!(parse("Ctrl+Shift"), None);
        assert_eq!(parse("F99"), None);
    }
}
