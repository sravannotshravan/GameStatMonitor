//! Controller input for the controller overlay, read through XInput: the standard Windows
//! gamepad API any app may call. Nothing touches the game.
//!
//! Xbox controllers, and PlayStation controllers through Steam Input or DS4Windows, show up
//! here. A controller hidden by HidHide is only visible through its virtual Xbox controller.

use eframe::egui;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows_sys::Win32::UI::Input::XboxController::{XInputGetState, XINPUT_STATE};

pub const DPAD_UP: u16 = 0x0001;
pub const DPAD_DOWN: u16 = 0x0002;
pub const DPAD_LEFT: u16 = 0x0004;
pub const DPAD_RIGHT: u16 = 0x0008;
pub const START: u16 = 0x0010;
pub const BACK: u16 = 0x0020;
pub const LTHUMB: u16 = 0x0040;
pub const RTHUMB: u16 = 0x0080;
pub const LSHOULDER: u16 = 0x0100;
pub const RSHOULDER: u16 = 0x0200;
pub const A: u16 = 0x1000;
pub const B: u16 = 0x2000;
pub const X: u16 = 0x4000;
pub const Y: u16 = 0x8000;

/// Stick movement below this (of 32767) counts as resting, not as input.
const DEADZONE: i32 = 7000;

#[derive(Clone, Copy, Debug, Default)]
pub struct Pad {
    pub connected: bool,
    pub slot: u32,
    pub buttons: u16,
    pub lt: u8,
    pub rt: u8,
    pub lx: i16,
    pub ly: i16,
    pub rx: i16,
    pub ry: i16,
    /// When the player last pressed something or moved a stick past the dead zone.
    pub last_input: Option<Instant>,
}

impl Pad {
    pub fn down(&self, mask: u16) -> bool {
        self.buttons & mask != 0
    }
    /// Stick position as -1..1 with up positive.
    pub fn stick(x: i16, y: i16) -> (f32, f32) {
        ((x as f32 / 32767.0).clamp(-1.0, 1.0), (y as f32 / 32767.0).clamp(-1.0, 1.0))
    }
    pub fn active(&self) -> bool {
        let moved = |x: i16, y: i16| (x as i32).abs() > DEADZONE || (y as i32).abs() > DEADZONE;
        self.buttons != 0 || self.lt > 30 || self.rt > 30 || moved(self.lx, self.ly) || moved(self.rx, self.ry)
    }
}

fn read(slot: u32) -> Option<(u32, Pad)> {
    let mut st: XINPUT_STATE = unsafe { std::mem::zeroed() };
    if unsafe { XInputGetState(slot, &mut st) } != 0 {
        return None;
    }
    let g = st.Gamepad;
    let pad = Pad {
        connected: true,
        slot,
        buttons: g.wButtons,
        lt: g.bLeftTrigger,
        rt: g.bRightTrigger,
        lx: g.sThumbLX,
        ly: g.sThumbLY,
        rx: g.sThumbRX,
        ry: g.sThumbRY,
        last_input: None,
    };
    Some((st.dwPacketNumber, pad))
}

/// Poll the first connected controller while `active` is set, and repaint `viewport` when its
/// state changes (at most about 60 times a second). Asking XInput about empty slots is slow,
/// so they are rechecked only every 2 s.
pub fn spawn(ctx: egui::Context, viewport: egui::ViewportId, active: Arc<AtomicBool>) -> Arc<Mutex<Pad>> {
    let shared = Arc::new(Mutex::new(Pad::default()));
    let out = shared.clone();
    std::thread::spawn(move || {
        let mut slot: Option<u32> = None;
        let mut last_scan = Instant::now() - Duration::from_secs(10);
        let mut last_packet = u32::MAX;
        let mut last_paint = Instant::now();
        let mut last_input: Option<Instant> = None;
        loop {
            if !active.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(400));
                continue;
            }
            if slot.is_none() && last_scan.elapsed() > Duration::from_secs(2) {
                last_scan = Instant::now();
                slot = (0..4).find(|&i| read(i).is_some());
                if slot.is_none() {
                    let was = std::mem::take(&mut *out.lock().unwrap());
                    if was.connected {
                        ctx.request_repaint_of(viewport);
                    }
                }
            }
            match slot.and_then(read) {
                Some((packet, mut pad)) => {
                    if pad.active() {
                        last_input = Some(Instant::now());
                    }
                    pad.last_input = last_input;
                    let changed = packet != last_packet;
                    last_packet = packet;
                    *out.lock().unwrap() = pad;
                    if changed && last_paint.elapsed() >= Duration::from_millis(16) {
                        last_paint = Instant::now();
                        ctx.request_repaint_of(viewport);
                    }
                }
                None if slot.is_some() => {
                    slot = None;
                    *out.lock().unwrap() = Pad::default();
                    ctx.request_repaint_of(viewport);
                }
                None => {}
            }
            std::thread::sleep(Duration::from_millis(if slot.is_some() { 8 } else { 250 }));
        }
    });
    shared
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resting_pad_is_idle() {
        let p = Pad { connected: true, lx: 3000, ly: -2500, ..Default::default() };
        assert!(!p.active());
        assert!(Pad { buttons: A, ..p }.active());
        assert!(Pad { rx: 20000, ..p }.active());
        assert!(Pad { lt: 200, ..p }.active());
    }

    #[test]
    fn stick_is_normalised() {
        assert_eq!(Pad::stick(32767, -32768), (1.0, -1.0));
        assert_eq!(Pad::stick(0, 0), (0.0, 0.0));
    }
}
