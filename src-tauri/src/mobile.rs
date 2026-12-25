//! Android: the audio engine and Bluetooth live in the Kotlin plugin (`mobile-plugin/`). This file
//! gives them the same shape as the desktop `audio::platform` module.

use crate::audio::{DeviceInventory, OutputParams, RouterState};
use crate::bluetooth;
use crate::config::{BufferPreset, OutputRowConfig};
use serde_json::json;
use tauri::{plugin::TauriPlugin, AppHandle, Emitter, Wry};
pub use tauri_plugin_syncall_mobile::call;
use tauri_plugin_syncall_mobile::Event;

pub fn init() -> TauriPlugin<Wry> {
    tauri_plugin_syncall_mobile::init(|app: &AppHandle, event: Event| {
        let _ = match event.name.as_str() {
            "bluetooth-discovery" => app.emit(&event.name, bluetooth::to_update(event.payload)),
            _ => app.emit(&event.name, event.payload),
        };
    })
}

pub fn list_devices() -> Result<DeviceInventory, String> {
    call("listOutputs", ())
}

pub fn start_routing(
    _app: AppHandle,
    state: &RouterState,
    _source_id: String,
    outputs: Vec<OutputRowConfig>,
) -> Result<(), String> {
    let preset = state.buffer_preset.lock().map(|p| *p).unwrap_or(BufferPreset::Balanced);
    let buffer_ms = preset.duration_hns() / 10_000;
    call("startRouting", json!({ "outputs": outputs, "bufferMs": buffer_ms }))
}

pub fn stop_routing(_state: &RouterState) {
    let _: Result<(), String> = call("stopRouting", ());
}

pub fn test_output(device_id: String) -> Result<(), String> {
    call("testOutput", json!({ "id": device_id }))
}

pub fn update_output(row_uid: &str, params: &OutputParams) -> Result<(), String> {
    let mut row = serde_json::to_value(params).map_err(|e| e.to_string())?;
    row["uid"] = json!(row_uid);
    call("updateOutput", row)
}

pub fn update_master(volume: f32, muted: bool) -> Result<(), String> {
    call("setMaster", json!({ "volume": volume, "muted": muted }))
}

pub fn set_system_bars(color: &str, dark: bool) -> Result<(), String> {
    call("setSystemBars", json!({ "color": color, "dark": dark }))
}
