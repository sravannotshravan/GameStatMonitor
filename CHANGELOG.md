# Changelog

## 0.1.4

**The real CPU temperature works with current LibreHardwareMonitor versions.** Since 0.9.5 it shares its readings in a different way, so the app kept showing "Chassis zone" instead. Turn on **Options > Remote Web Server > Run** in LibreHardwareMonitor, and the app reads it from there. The [README](https://github.com/sravannotshravan/GameStatMonitor#cpu-temperature) has the steps. Versions up to 0.9.4 still work as before.

In the Temperatures pane:

- The CPU and GPU are no longer listed twice while LibreHardwareMonitor runs.
- A drive's warning and critical limits aren't shown as temperatures.
- The chassis line no longer drops to zero when it isn't being read.

Install this version over the one you have. Your settings and layout are kept.

## 0.1.3

Fixes:

- **Missing FPS details.** Closing the stats could leave a Windows trace running. After that, PresentMon in other tools could get no frames, so their FPS, lows and frame times went missing. The trace now ends with the stats.
- **Ordinary apps shown as games.** With RTSS running, apps that draw with the GPU, such as Quick Share, could open the stats. Now only games do.
- On the first setup page, "In use now" no longer overlaps "Second-screen dashboard".

Install this version over the one you have. Your settings and layout are kept.

## 0.1.2

**Check for updates.** There's a new button at the top right of the dashboard. If a newer version is out, press it again to open the download page.

The app goes online only when you press that button, and only to ask GitHub for the latest version number. It never checks by itself, and the watcher stays completely offline.

If you have 0.1.0 or 0.1.1, install this version over it. Your settings and layout are kept.

## 0.1.1

**New layout editor.** Press **Layout** on the dashboard, then arrange it directly:

- Drag a pane to move it. The others make room as you go.
- Drag a pane's corner to resize it.
- Press × to remove a pane, and **+ Add pane** to bring one back.
- Undo, reset, and choose 2 to 6 columns.

Also:

- The dashboard's header buttons work with screen readers.
- The watcher's memory use is stated correctly: about 20 MB.

Your settings and layout are kept when you install over 0.1.0.

## 0.1.0

First public release: second-screen dashboard, on-screen overlay, automatic view, setup wizard, benchmarks, recording and a controller overlay.
