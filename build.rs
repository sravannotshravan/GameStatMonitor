//! Gives the exe its icon and version details, as shown in Explorer and the Start menu.
fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut r = winresource::WindowsResource::new();
        r.set_icon("assets/icon.ico").set("ProductName", "Game Stat Monitor").set("FileDescription", "Game Stat Monitor");
        r.compile().expect("embed the icon (needs the Windows SDK)");
    }
}
