# Game Stat Monitor: guide for contributors

For people and AI coding agents. Read [README.md](README.md) first for what the app does.

A Windows app in Rust (edition 2024) with an egui interface. One exe plays several roles, chosen by its arguments in `src/main.rs`.

## Commands

```powershell
cargo test --release                                             # all tests
cargo build --release                                            # target\release\GameStatMonitor.exe
powershell -ExecutionPolicy Bypass -File .\installer\build.ps1   # installer, needs Inno Setup 6
```

Handy while developing:

- `GameStatMonitor.exe --setup` opens the setup. Set `GSM_SETUP_STEP` to 0-6 to start on a given page.
- `--settings overlay` opens the settings on a tab.
- `--pid <pid>` shows the dashboard for one process. Set `GSM_DEV_ANY_SCREEN=1` if you have only one screen, or to run it beside an installed copy.
- Settings are stored next to the exe. Copy the exe to an empty folder to test without touching your own.
- Only one watcher, one stats window and one setup window can run at a time. If yours exits at once, another copy is open.

## Where things are

| File | What it does |
| --- | --- |
| `src/main.rs` | Picks the role: watcher, setup, dashboard, overlay, settings or export |
| `src/watcher.rs`, `src/autostart.rs` | Background watcher, and starting it with Windows |
| `src/game.rs` | Recognises games and the features they ship |
| `src/sources.rs` | NVML, PresentMon, RTSS, Afterburner and temperature readings |
| `src/gpus.rs` | Finds which GPU the game runs on |
| `src/ui.rs`, `src/layout.rs` | Dashboard panes and their layout |
| `src/ui/arrange.rs` | The layout editor: moving, resizing, adding and removing panes |
| `src/ui/setup.rs`, `src/ui/studio.rs` | Setup wizard; settings, live overlays and benchmarks |
| `src/overlay.rs`, `src/controller.rs` | Drawing the stats and controller overlays |
| `src/recorder.rs`, `src/telemetry.rs`, `src/export.rs`, `src/vrender.rs`, `src/audio.rs` | Recording, then drawing the overlays into the video |
| `src/settings.rs`, `src/hotkeys.rs` | Settings file and shortcuts |
| `src/update.rs` | The "Check for updates" button |
| `src/win.rs` | Windows API helpers |

To add an overlay stat: add it to `OvItem` in `settings.rs`, draw it in `overlay.rs`, fill it in `feed()` in `ui/studio.rs`, and save it in `telemetry.rs` so recordings show it too.

## Rules that must hold

- **Never touch the game.** No injection, hooks, or reading or writing game memory. Open game processes with `PROCESS_QUERY_LIMITED_INFORMATION` only.
- **Never work around anti-cheat.** If it blocks a reading, say so in the interface. Overlays stay off by default in games with kernel anti-cheat.
- **Stay offline.** The only internet request is the update check in `src/update.rs`, made only when someone presses **Check for updates**. No telemetry, no automatic checks, and the watcher never goes online.
- **Keep the watcher tiny.** It checks every 2 seconds and takes no screenshots. If you change what it does, update `WATCHER_NOTE` in `ui/setup.rs` and the README, and measure it again.
- **End PresentMon's trace.** A killed PresentMon leaves its trace session running, and that stops every other PresentMon on the PC from getting frames. `sources.rs` ends it by name.
- **Show honest numbers.** Show `--` and a reason when a reading is missing. Never show another GPU's numbers or an estimate as if it were measured.
- **Don't cost the game performance.** Slow work goes on a background thread (`win::background_thread`).
- **Old settings files must still load.** Unknown or bad values fall back to defaults.

## Style

- Match the code around you. Comments say why, not what.
- Interface text is short, plain and specific. Name the thing and what to do about it.
- Keep dependencies few. Small Windows calls are written by hand.
- Test parsing, choices and maths with unit tests. Check interface changes by running the app.

## Pull requests

- Keep each one to a single change, and start with the problem it solves.
- Run `cargo test --release`. List what you tried by hand: game, GPU, Windows version and number of screens.
- Say what you didn't test. AMD, Intel and single-screen results are especially welcome.
- Add a screenshot for interface changes.
- If AI helped write the change, say which tool. You are responsible for what you submit.
- Don't commit settings, recordings, benchmark results or personal paths.
- Only add pictures you have the right to share, and credit them in the README.
