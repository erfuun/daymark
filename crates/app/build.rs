//! Embeds the app icon and version info into `daymark.exe`.
//!
//! The icon is resource ordinal 1, which gpui-pre-windows loads for every window class, so the
//! windows and the taskbar show it too.

fn main() {
    println!("cargo:rerun-if-changed=assets/icons/daymark.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let mut res = winresource::WindowsResource::new();
    res.set_icon("assets/icons/daymark.ico")
        .set("ProductName", "Daymark Desktop")
        .set("FileDescription", "Daymark Desktop")
        .set("InternalName", "daymark.exe")
        .set("OriginalFilename", "daymark.exe");
    if let Err(e) = res.compile() {
        panic!("could not embed the Windows resources: {e}");
    }
}
