//! Shortcuts to the system settings pages.

#[cfg(target_os = "windows")]
fn open(target: &str) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    std::process::Command::new("cmd")
        .args(["/C", "start", "", target])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

#[cfg(target_os = "macos")]
fn open(target: &str) -> Result<(), String> {
    std::process::Command::new("open").arg(target).spawn().map(|_| ()).map_err(|e| e.to_string())
}

#[cfg(target_os = "linux")]
fn open(target: &str) -> Result<(), String> {
    let (app, panel) = target.split_once(' ').unwrap_or((target, ""));
    std::process::Command::new(app)
        .spawn()
        .or_else(|_| std::process::Command::new("gnome-control-center").arg(panel).spawn())
        .map(|_| ())
        .map_err(|e| e.to_string())
}

#[cfg(target_os = "android")]
fn open(target: &str) -> Result<(), String> {
    crate::mobile::call("openSettings", serde_json::json!({ "page": target }))
}

pub fn open_bluetooth() -> Result<(), String> {
    open(if cfg!(target_os = "windows") {
        "ms-settings:bluetooth"
    } else if cfg!(target_os = "macos") {
        "x-apple.systempreferences:com.apple.BluetoothSettings"
    } else if cfg!(target_os = "android") {
        "bluetooth"
    } else {
        "blueman-manager bluetooth"
    })
}

pub fn open_sound() -> Result<(), String> {
    open(if cfg!(target_os = "windows") {
        "ms-settings:sound"
    } else if cfg!(target_os = "macos") {
        "x-apple.systempreferences:com.apple.Sound-Settings.extension"
    } else if cfg!(target_os = "android") {
        "sound"
    } else {
        "pavucontrol sound"
    })
}
