#![windows_subsystem = "windows"]

mod audio;
mod autostart;
mod bench;
mod controller;
mod export;
mod game;
mod gpus;
mod hotkeys;
mod layout;
mod overlay;
mod recorder;
mod settings;
mod sources;
mod telemetry;
mod ui;
mod update;
mod vrender;
mod watcher;
mod win;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if let Some(raw) = args.iter().position(|a| a == "--export").and_then(|i| args.get(i + 1)) {
        export::run(raw.into());
        return;
    }
    // For the install scripts: turn the watcher on or off, or start it again after an update.
    if let Some(v) = args.iter().position(|a| a == "--autostart").and_then(|i| args.get(i + 1)) {
        let mut s = settings::Settings::load();
        s.watch = v == "on";
        s.save();
        autostart::set(s.watch);
        return;
    }
    let resume = args.iter().any(|a| a == "--resume");
    if resume && !settings::Settings::load().watch {
        return;
    }
    if resume || args.iter().any(|a| a == "--watch") {
        win::low_impact(true);
        watcher::run();
        return;
    }
    win::set_dpi_aware();
    win::low_impact(false);
    if args.iter().any(|a| a == "--setup") {
        ui::setup::run();
        return;
    }
    let pid: Option<u32> = args.iter().position(|a| a == "--pid").and_then(|i| args.get(i + 1)).and_then(|s| s.parse().ok());
    // `--settings [tab]` opens the settings page, optionally on a tab ("look", "recording", …).
    let open = args.iter().position(|a| a == "--settings").map(|i| args.get(i + 1).cloned().unwrap_or_default());
    let s = settings::Settings::load();
    let second = win::target_monitor().is_some() || win::dev_any_screen();
    let overlay = s.view.resolve(second) == settings::View::Overlay;
    // Opened by hand before setup, or with a dashboard that has no screen to go on.
    if pid.is_none() && open.is_none() && (!s.setup_done || (!overlay && !second)) {
        ui::setup::run();
        return;
    }
    // Opened from the Start menu: make sure something is waiting for games. In overlay mode that
    // is the watcher even when it doesn't start with Windows; it then runs until sign-out.
    if pid.is_none() && open.is_none() && (overlay || s.watch) {
        autostart::start();
    }
    let surface = if pid.is_none() && (overlay || !second) {
        ui::Surface::Settings
    } else if overlay {
        ui::Surface::Overlay
    } else if second {
        ui::Surface::Dashboard
    } else {
        return; // single screen: never cover the game
    };
    let lock = if surface == ui::Surface::Settings { "Local\\GameStatMonitorSettings" } else { "Local\\GameStatMonitorWindow" };
    if !win::dev_any_screen() && !win::single_instance(lock) {
        return; // one of each at a time
    }
    ui::run(pid, open, surface);
}
