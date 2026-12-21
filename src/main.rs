#![windows_subsystem = "windows"]

mod audio;
mod bench;
mod controller;
mod export;
mod game;
mod hotkeys;
mod layout;
mod overlay;
mod recorder;
mod settings;
mod sources;
mod telemetry;
mod ui;
mod vrender;
mod watcher;
mod win;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if let Some(raw) = args.iter().position(|a| a == "--export").and_then(|i| args.get(i + 1)) {
        export::run(raw.into());
        return;
    }
    if args.iter().any(|a| a == "--watch") {
        win::low_impact(true);
        watcher::run();
        return;
    }
    win::set_dpi_aware();
    win::low_impact(false);
    if win::target_monitor().is_none() && !win::dev_any_screen() {
        return; // single screen: never cover the game
    }
    if !win::single_instance("Local\\GameStatMonitorWindow") {
        return; // one dashboard at a time
    }
    let pid = args
        .iter()
        .position(|a| a == "--pid")
        .and_then(|i| args.get(i + 1))
        .and_then(|s| s.parse().ok());
    // `--settings [tab]` opens the settings page, optionally on a tab ("look", "recording", …).
    let settings = args.iter().position(|a| a == "--settings").map(|i| args.get(i + 1).cloned().unwrap_or_default());
    ui::run(pid, settings);
}
