//! Starting the background watcher at sign-in: one value under the current user's Run key,
//! which Windows also lists under Task Manager > Startup apps.

use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RegDeleteKeyValueW, RegSetKeyValueW};

use crate::win::wide;

const KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const NAME: &str = "Game Stat Monitor";

fn command(exe: &std::path::Path) -> String {
    format!("\"{}\" --watch", exe.display())
}

/// Turn the watcher on (now and at every sign-in) or off. A running watcher sees the setting
/// change and leaves by itself.
pub fn set(on: bool) {
    let Ok(exe) = std::env::current_exe() else { return };
    let (key, name) = (wide(KEY), wide(NAME));
    unsafe {
        if on {
            let v = wide(&command(&exe));
            RegSetKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), REG_SZ, v.as_ptr().cast(), (v.len() * 2) as u32);
        } else {
            RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr());
        }
    }
    // Earlier versions used a Startup shortcut; it would start a second copy, or ignore "off".
    if let Some(d) = std::env::var_os("APPDATA") {
        let _ = std::fs::remove_file(std::path::Path::new(&d).join(r"Microsoft\Windows\Start Menu\Programs\Startup\Game Stat Monitor.lnk"));
    }
    if on {
        start();
    }
}

/// Start the watcher now; it exits at once if one is already running.
pub fn start() {
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::process::Command::new(exe).arg("--watch").spawn();
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn path_with_spaces_is_quoted() {
        let c = super::command(std::path::Path::new(r"C:\Program Files\GSM\GameStatMonitor.exe"));
        assert_eq!(c, r#""C:\Program Files\GSM\GameStatMonitor.exe" --watch"#);
    }
}
