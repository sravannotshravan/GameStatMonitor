//! Background watcher (started from the Startup folder): opens the monitor on the second
//! screen when a game starts rendering, and closes it when the game exits.

use std::collections::HashSet;
use std::process::{Child, Command};
use std::time::Duration;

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
    let mut child: Option<(u32, Child)> = None;
    let mut dismissed: HashSet<u32> = HashSet::new();
    let mut candidate: Option<u32> = None;

    loop {
        std::thread::sleep(Duration::from_secs(2));

        let dual = win::target_monitor().is_some();
        if let Some((pid, c)) = &mut child {
            let game_alive = win::process_alive(*pid);
            if !dual {
                // Down to one screen: close the monitor, and reopen it if the screen returns.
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
        if !dual {
            candidate = None;
            continue; // only on a two-screen setup
        }
        let rtss = sources::read_rtss();
        let found = game::detect(rtss.as_deref()).filter(|p| !dismissed.contains(p));
        // Require the same game on two polls in a row to skip loading screens of launchers.
        match (found, candidate) {
            (Some(p), Some(c)) if p == c => {
                if let Ok(c) = Command::new(&exe).args(["--pid", &p.to_string()]).spawn() {
                    child = Some((p, c));
                }
                candidate = None;
            }
            (f, _) => candidate = f,
        }
    }
}
