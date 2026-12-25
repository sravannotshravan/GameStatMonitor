<p align="center"><img src="assets/icon.png" width="96" alt="Game Stat Monitor icon"></p>

<h1 align="center">Game Stat Monitor</h1>

<p align="center">
  Live game stats for Windows, on a second screen or as a slim overlay on your game.<br>
  It opens by itself when a game starts and closes when you quit.<br>
  Written in <a href="https://www.rust-lang.org/">Rust</a>.
</p>

<p align="center">
  <a href="https://github.com/sravannotshravan/GameStatMonitor/actions/workflows/build.yml"><img src="https://github.com/sravannotshravan/GameStatMonitor/actions/workflows/build.yml/badge.svg" alt="Build status"></a>
  <a href="https://www.rust-lang.org/"><img src="https://img.shields.io/badge/Rust-2024_edition-b7410e?logo=rust" alt="Rust, 2024 edition"></a>
</p>

<p align="center">
  <a href="https://github.com/sravannotshravan/GameStatMonitor/releases">Download</a> ·
  <a href="#getting-started">Getting started</a> ·
  <a href="#games-with-anti-cheat">Anti-cheat</a> ·
  <a href="#something-not-working">Help</a> ·
  <a href="#roadmap">Roadmap</a> ·
  <a href="CONTRIBUTING.md">Contributing</a>
</p>

![The dashboard while Minecraft runs](docs/dashboard.png)

## Features

- **Second-screen dashboard:** FPS, 1% and 0.1% lows, every frame time, GPU and CPU load, temperatures, memory, power, latency and network.
- **On-screen overlay:** one line or a panel, click-through. Tick the stats you want and drag them into order.
- **Automatic view:** the dashboard when a second screen is connected, the overlay when it isn't.
- **Shows the GPU in use:** on PCs with two graphics cards, the stats follow the one your game really runs on.
- **Controller overlay:** Xbox or PlayStation buttons, drawn as you press them.
- **Recording:** uses your graphics card's encoder (NVENC, AMF or Quick Sync). Overlays are added after the game closes.
- **Benchmarks:** timed runs with average FPS, lows and stutters, saved as CSV.
- **Arrange it your way:** drag panes to move them, drag a corner to resize, and add or remove panes.
- **Step-by-step setup** on first run, with live previews.

## Three ways to see your stats

| On-screen overlay | Automatic | Second-screen dashboard |
| :---: | :---: | :---: |
| ![A bar of stats on top of the game](docs/view-overlay.png) | ![Overlay and dashboard, split by a slanted line](docs/view-auto.png) | ![A desk with the dashboard on a second screen](docs/view-dashboard.png) |
| A slim bar on your game. Works with one screen. | The dashboard with a second screen, the overlay without. | Full screen, away from your game. |

You choose in the setup, and can change it any time:

![The first setup page: overlay, automatic or dashboard](docs/setup.png)

Press **Layout** on the dashboard to arrange it:

![Editing the layout, with the menu for adding panes open](docs/layout.png)

The GPU tile shows which card is working, here an RTX 4060 and then a Radeon 890M in the same laptop:

![GPU load tiles for an NVIDIA and an AMD card](docs/gpu-in-use.png)

## Requirements

- Windows 10 or 11. Developed and tested on Windows 11 with an NVIDIA GPU. NVIDIA cards show every GPU stat. On AMD and Intel GPUs you get the game's load and memory use; temperature, power and clock aren't supported yet.
- **For FPS:** [PresentMon](https://github.com/GameTechDev/PresentMon). The app finds the copy installed by AMD Software, Intel PresentMon or NVIDIA FrameView. Otherwise, put the console version next to `GameStatMonitor.exe` and name it `PresentMon.exe`. If Windows refuses access, add your account to the "Performance Log Users" group and sign in again.
- **For recording:** [FFmpeg](https://ffmpeg.org/) (`winget install Gyan.FFmpeg`).
- **For the real CPU temperature (optional):** [LibreHardwareMonitor](#cpu-temperature) or MSI Afterburner, running in the background.

### CPU temperature

Windows doesn't give the CPU's own temperature, so the app reads it from [LibreHardwareMonitor](https://github.com/LibreHardwareMonitor/LibreHardwareMonitor):

1. Install it with `winget install LibreHardwareMonitor.LibreHardwareMonitor`. This also installs PawnIO, the driver it reads the sensor with.
2. Open it. It asks for admin rights, which the sensor needs.
3. Turn on **Options > Remote Web Server > Run**. The app reads that page on your own PC, on port 8085.
4. To have it every time, also turn on **Run On Windows Startup**, **Start Minimized** and **Minimize To Tray**.

The page has no password and can also set fan speeds where the hardware allows it. If Windows asks about network access for it, choose **Cancel**: the app doesn't need it. We don't know how each anti-cheat treats PawnIO, so close LibreHardwareMonitor if a game complains.

## Getting started

1. Download `GameStatMonitor-Setup-<version>.exe` from the [Releases page](https://github.com/sravannotshravan/GameStatMonitor/releases) and run it. It doesn't need admin rights. If there's no release yet, [build it yourself](#build-it-yourself).
2. The installer isn't code-signed, so Windows SmartScreen may warn about an unknown publisher.
3. Follow the installer. When it finishes, the setup opens by itself.

   <img src="docs/installer.png" width="480" alt="The installer's first page">

4. Answer the setup questions: overlay, dashboard or automatic, and whether to keep the background watcher running.
5. Start a game. If you turned the watcher off, open Game Stat Monitor from the Start menu first.

To remove the app, go to **Settings > Apps > Installed apps**. Uninstalling asks whether to delete your settings and benchmark results too.

Your settings and benchmark results stay in the app's folder, `%LOCALAPPDATA%\Programs\Game Stat Monitor`. The app never sends them anywhere.

## Updates

Press **Check for updates** at the top right of the dashboard. If there's a newer version, the button changes to **Get** and its number. Press it again to open the download page, then run the new installer over your current copy. Your settings and layout are kept.

This is the only time the app goes online. It asks GitHub for the latest version number, and only when you press the button. Like any website you visit, GitHub sees your IP address.

## The background watcher

If you leave it on, a small watcher starts with Windows and opens your stats when a game starts. It checks every 2 seconds whether the window in front is a game.

- It takes no screenshots and works completely offline.
- It never changes your games or reads their memory. It does look at a game's program file to recognise it.
- It used about 20 MB of memory and at most 0.1% of one processor core when measured on the author's PC.

You can turn it off in the setup, or in Settings on the General tab. Then open the app yourself before you play. In overlay mode, opening the app starts the watcher until you sign out.

## Default shortcuts

| Keys | Action |
| --- | --- |
| Ctrl+Shift+F9 | Show or hide the stats overlay |
| Ctrl+Shift+F10 | Show or hide the controller |
| Ctrl+Shift+F11 | Start or stop a benchmark |
| Ctrl+Shift+F12 | Start or stop recording |

## Games with anti-cheat

The app doesn't inject into games, hook them or read their memory. Its overlays stay hidden by default in games with kernel anti-cheat.

Some anti-cheat software also blocks FPS capture while the game runs. EA Javelin in Apex Legends does this, and the dashboard then says "FPS capture blocked". The other stats keep working.

For FPS in those games, we recommend [MSI Afterburner](https://www.msi.com/Landing/afterburner/graphics-cards) with RivaTuner Statistics Server (RTSS):

1. Install Afterburner and tick RTSS in its installer. Use RTSS 7.3.6 or newer: [MSI says](https://us.msi.com/blog/battlefield-6-beta-msi-afterburner-how-to-setup-guide) EA's anti-cheat blocks 7.3.5 and older.
2. Start RTSS before the game.
3. This app reads FPS from RTSS automatically.

This doesn't get around anti-cheat. RTSS loads into the game, and each anti-cheat decides whether to allow it. Check your game's rules first, and close RTSS if the game complains. FPS through RTSS 7.3.7 worked in Apex Legends (EA Javelin) on the author's PC. Other games, including those with Ricochet, haven't been tested.

## Something not working?

| What you see | What to do |
| --- | --- |
| No FPS | Install PresentMon and check the "Performance Log Users" group (see [Requirements](#requirements)) |
| "FPS capture blocked" | The game's anti-cheat is blocking it (see [Games with anti-cheat](#games-with-anti-cheat)) |
| CPU temperature says "Chassis zone" | [Set up LibreHardwareMonitor](#cpu-temperature), including its web server, or start MSI Afterburner |
| The overlay doesn't appear | Use borderless or windowed mode, press Ctrl+Shift+F9, and check that the game doesn't use kernel anti-cheat |
| The dashboard doesn't open | It needs a second screen. Choose the automatic view to get the overlay when there isn't one |

Still stuck? [Open an issue](https://github.com/sravannotshravan/GameStatMonitor/issues) with your Windows version, GPU, game and number of screens.

## Roadmap

- **Phone app.** Use your phone or tablet as the second screen, with live stats sent from your PC over your home Wi-Fi. It would be optional and off by default, so nothing is sent unless you turn it on.
- **macOS version.** The interface, settings and benchmarks should carry over. Sensors, game detection, overlays and recording need Mac versions. FPS is the open question, because macOS has no direct match for PresentMon. It also needs testing on a real Mac, so help is welcome.
- Temperature, power and clock for AMD and Intel GPUs.
- Test more anti-cheat games with RTSS. Apex Legends works so far.

## Build it yourself

The app is written in Rust, with [egui](https://github.com/emilk/egui) for the interface. It builds to a single exe.

You need [Rust](https://rustup.rs/) with the Visual Studio C++ build tools, and [Inno Setup 6](https://jrsoftware.org/isinfo.php) for the installer.

```powershell
cargo test --release
powershell -ExecutionPolicy Bypass -File .\installer\build.ps1
```

The installer lands in `target\installer`. To publish a version, set it in `Cargo.toml`, add its notes to [CHANGELOG.md](CHANGELOG.md) and push a tag such as `v0.1.1`. GitHub then builds the installer and publishes the release.

To run without the installer, copy `target\release\GameStatMonitor.exe` into a folder named `app` and run `install.ps1`. `uninstall.ps1` undoes that.

Set `GSM_SETUP_STEP` to 0-6 to open the setup on a given page (`GameStatMonitor.exe --setup`).

Want to help? Start with [CONTRIBUTING.md](CONTRIBUTING.md).

This project was written with help from Claude (Anthropic).

## Licence and credits

The code is under the [MIT licence](LICENSE). These pictures are not covered by it:

- `assets/overlay.png`, and the game shown in `assets/dashboard.png` and the setup pictures in `docs/`: a screenshot of Black Mesa, © Crowbar Collective.
- `assets/dashboard.png`: the author's desk photo, restyled with an AI image generator (Google Gemini), with the screens added afterwards. The numbers are examples.
- `docs/dashboard.png` shows Minecraft's name only. Minecraft is a trademark of Microsoft.
- `assets/logos/`: the NVIDIA, AMD and Intel logos are trademarks of their owners, redrawn here only to show whose hardware is in your PC.

Not affiliated with any of the companies or games named here.
