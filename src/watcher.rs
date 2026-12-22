//! Background watcher (started at sign-in, see `autostart.rs`): opens the monitor on the second
//! screen (or just the overlay, as chosen in setup) when a game starts rendering, and closes
//! it when the game exits.

use std::collections::HashSet;
use std::process::{Child, Command};
use std::time::Duration;

use crate::settings::{Settings, View};
use crate::{game, sources, win};

/// Ask the dashboard to close so it can finish a recording, then make sure it is gone.
fn close(c: &mut Child) {
    if win::request_close(c.id()) {
        for _ in 0..60 {
            if let Ok(Some(_)) = c.try_wait() {
                return;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    }
    let _ = c.kill();
    let _ = c.wait();
}

pub fn run() {
    if !win::single_instance("Local\\GameStatMonitorWatcher") {
        return;
    }
    let exe = std::env::current_exe().expect("own path");
    if !Settings::load().setup_done {
        let _ = Command::new(&exe).arg("--setup").spawn(); // first run: ask once
    }
    let mut was_on = Settings::load().watch;
    let mut child: Option<(u32, Child, View)> = None;
    let mut dismissed: HashSet<u32> = HashSet::new();
    let mut candidate: Option<u32> = None;

    loop {
        std::thread::sleep(Duration::from_secs(2));

        let set = Settings::load();
        // The overlay goes on the game's own screen; the dashboard needs a second one.
        let second = win::target_monitor().is_some();
        let view = set.view.resolve(second);
        if was_on && !set.watch && child.is_none() {
            return; // switched off in the settings; a game being shown is seen out first
        }
        was_on |= set.watch;
        let can_show = view == View::Overlay || second;
        if let Some((pid, c, shown)) = &mut child {
            let game_alive = win::process_alive(*pid);
            if !can_show || *shown != view {
                // A screen came or went, or the choice changed: close it, and reopen it as needed.
                close(c);
                child = None;
                continue;
            }
            match c.try_wait() {
                Ok(Some(_)) => {
                    // The user closed the monitor: leave this game alone.
                    if game_alive {
                        dismissed.insert(*pid);
                    }
                    child = None;
                }
                _ if !game_alive => {
                    close(c);
                    child = None;
                }
                _ => {}
            }
            continue;
        }

        dismissed.retain(|p| win::process_alive(*p));
        if !can_show {
            candidate = None;
            continue;
        }
        let rtss = sources::read_rtss();
        let found = game::detect(rtss.as_deref()).filter(|p| !dismissed.contains(p));
        // Require the same game on two polls in a row to skip loading screens of launchers.
        match (found, candidate) {
            (Some(p), Some(c)) if p == c => {
                if let Ok(c) = Command::new(&exe).args(["--pid", &p.to_string()]).spawn() {
                    child = Some((p, c, view));
                }
                candidate = None;
            }
            (f, _) => candidate = f,
        }
    }
}
