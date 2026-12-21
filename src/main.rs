#![windows_subsystem = "windows"]

mod game;
mod layout;
mod sources;
mod ui;
mod watcher;
mod win;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--watch") {
        win::low_impact(true);
        watcher::run();
        return;
    }
    win::set_dpi_aware();
    win::low_impact(false);
    if win::target_monitor().is_none() {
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
    ui::run(pid);
}
