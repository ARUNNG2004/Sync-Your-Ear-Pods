mod audio;
mod config;
mod dsp;
mod scanner;

use audio::{
    list_devices, start_hotplug_watcher, start_routing as start_audio_routing,
    stop_routing as stop_audio_routing, test_output as run_test_output, DeviceInventory,
    OutputParams, RouterState,
};
use config::{migrate_config, AppConfig, BufferPreset, OutputRowConfig};
use dsp::ChannelMode;
use scanner::{BluetoothDeviceEntry, DeviceScanner, OsDeviceScanner};
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::Ordering;
#[cfg(desktop)]
use tauri::{
    menu::{Menu, MenuItem},
    tray::TrayIconBuilder,
};
use tauri::{AppHandle, Emitter, Manager, State};
#[cfg(desktop)]
use tauri_plugin_autostart::MacosLauncher;
#[cfg(desktop)]
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};

fn config_file_path(app: &AppHandle) -> Result<PathBuf, String> {
    let dir = app
        .path()
        .app_config_dir()
        .map_err(|e| format!("Config dir error: {e}"))?;
    fs::create_dir_all(&dir).map_err(|e| format!("Create dir error: {e}"))?;
    Ok(dir.join("sync_your_ear_pods_config.json"))
}

#[tauri::command]
fn list_audio_devices() -> Result<DeviceInventory, String> {
    list_devices()
}

#[tauri::command]
fn start_routing(
    app: AppHandle,
    state: State<'_, RouterState>,
    source_id: String,
    outputs: Vec<OutputRowConfig>,
) -> Result<(), String> {
    state.log(&format!(
        "Start routing: src={source_id}, outputs={}",
        outputs.len()
    ));
    start_audio_routing(app, &state, source_id, outputs)
}

#[tauri::command]
fn stop_routing(state: State<'_, RouterState>) {
    state.log("Stop routing");
    stop_audio_routing(&state);
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
fn update_output_params(
    state: State<'_, RouterState>,
    row_uid: String,
    enabled: bool,
    volume: f32,
    muted: bool,
    delay_ms: u32,
    bass_db: f32,
    treble_db: f32,
    channel_mode: ChannelMode,
) -> Result<(), String> {
    let mut map = state.params.lock().map_err(|_| "Lock poisoned")?;
    map.insert(
        row_uid,
        OutputParams {
            enabled,
            volume,
            muted,
            delay_ms,
            bass_db,
            treble_db,
            channel_mode,
        },
    );
    Ok(())
}

#[tauri::command]
fn set_master_params(
    state: State<'_, RouterState>,
    volume: f32,
    muted: bool,
) -> Result<(), String> {
    state
        .master_volume
        .store(volume.to_bits(), Ordering::Relaxed);
    state.master_muted.store(muted, Ordering::Relaxed);
    Ok(())
}

#[tauri::command]
fn set_buffer_preset(state: State<'_, RouterState>, preset: BufferPreset) -> Result<(), String> {
    if let Ok(mut guard) = state.buffer_preset.lock() {
        *guard = preset;
    }
    Ok(())
}

#[tauri::command]
fn test_output(device_id: String) -> Result<(), String> {
    std::thread::spawn(move || {
        let _ = run_test_output(device_id);
    });
    Ok(())
}

#[tauri::command]
fn auto_sync_click(device_ids: Vec<String>) -> Result<(), String> {
    for id in device_ids {
        std::thread::spawn(move || {
            let _ = run_test_output(id);
        });
    }
    Ok(())
}

#[tauri::command]
fn load_config(app: AppHandle) -> Result<AppConfig, String> {
    let path = config_file_path(&app)?;
    if !path.exists() {
        // Check legacy config file names for seamless migration
        if let Some(parent) = path.parent() {
            for legacy in ["pairo_config.json", "soundsplit_config.json"] {
                let legacy_path = parent.join(legacy);
                if legacy_path.exists() {
                    if let Ok(raw) = fs::read_to_string(&legacy_path) {
                        if let Ok(migrated) = migrate_config(&raw) {
                            return Ok(migrated);
                        }
                    }
                }
            }
        }
        return Ok(AppConfig::default());
    }
    let raw = fs::read_to_string(path).map_err(|e| format!("Read config error: {e}"))?;
    migrate_config(&raw)
}

#[tauri::command]
fn save_config(app: AppHandle, config: AppConfig) -> Result<(), String> {
    let path = config_file_path(&app)?;
    let raw = serde_json::to_string_pretty(&config).map_err(|e| format!("JSON error: {e}"))?;
    fs::write(path, raw).map_err(|e| format!("Write config error: {e}"))
}

#[tauri::command]
fn reset_config(app: AppHandle) -> Result<(), String> {
    let path = config_file_path(&app)?;
    if path.exists() {
        fs::remove_file(path).map_err(|e| format!("Remove error: {e}"))?;
    }
    Ok(())
}

#[tauri::command]
fn get_config_path(app: AppHandle) -> Result<String, String> {
    Ok(config_file_path(&app)?.to_string_lossy().to_string())
}

#[tauri::command]
fn open_config_folder(app: AppHandle) -> Result<(), String> {
    let path = config_file_path(&app)?;
    let dir = path.parent().ok_or("No parent dir")?;
    #[cfg(target_os = "windows")]
    Command::new("explorer")
        .arg(dir)
        .spawn()
        .map_err(|e| e.to_string())?;
    #[cfg(target_os = "macos")]
    Command::new("open")
        .arg(dir)
        .spawn()
        .map_err(|e| e.to_string())?;
    #[cfg(target_os = "linux")]
    Command::new("xdg-open")
        .arg(dir)
        .spawn()
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
fn scan_bluetooth_devices() -> Vec<BluetoothDeviceEntry> {
    OsDeviceScanner.scan()
}

#[tauri::command]
fn open_bluetooth_settings() -> Result<(), String> {
    OsDeviceScanner.open_bluetooth_settings()
}

#[tauri::command]
fn open_sound_settings() -> Result<(), String> {
    OsDeviceScanner.open_sound_settings()
}

#[tauri::command]
fn open_external_url(url: String) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    Command::new("cmd")
        .args(["/C", "start", "", &url])
        .spawn()
        .map_err(|e| e.to_string())?;
    #[cfg(target_os = "macos")]
    Command::new("open")
        .arg(&url)
        .spawn()
        .map_err(|e| e.to_string())?;
    #[cfg(target_os = "linux")]
    Command::new("xdg-open")
        .arg(&url)
        .spawn()
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
fn set_mini_mode(app: AppHandle, mini: bool) -> Result<(), String> {
    #[cfg(desktop)]
    if let Some(win) = app.get_webview_window("main") {
        if mini {
            let _ = win.set_always_on_top(true);
            let _ = win.set_size(tauri::LogicalSize::new(420.0, 260.0));
        } else {
            let _ = win.set_always_on_top(false);
            let _ = win.set_size(tauri::LogicalSize::new(980.0, 660.0));
        }
    }
    #[cfg(not(desktop))]
    let _ = (app, mini);
    Ok(())
}

#[tauri::command]
fn copy_diagnostics(app: AppHandle, state: State<'_, RouterState>) -> String {
    let inv = list_devices().ok();
    let logs = state
        .log_lines
        .lock()
        .map(|l| l.join("\n"))
        .unwrap_or_default();
    let cfg_path = config_file_path(&app)
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();
    format!(
        "SyncAll v0.2.0\nOS: {}\nConfig: {}\nSources: {}\nOutputs: {}\n\nRecent Logs:\n{}",
        std::env::consts::OS,
        cfg_path,
        inv.as_ref().map(|i| i.sources.len()).unwrap_or(0),
        inv.as_ref().map(|i| i.outputs.len()).unwrap_or(0),
        logs
    )
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let mut builder = tauri::Builder::default();

    #[cfg(desktop)]
    {
        builder = builder
            .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
                if let Some(win) = app.get_webview_window("main") {
                    let _ = win.show();
                    let _ = win.set_focus();
                }
            }))
            .plugin(tauri_plugin_autostart::init(
                MacosLauncher::LaunchAgent,
                Some(vec!["--minimized"]),
            ))
            .plugin(
                tauri_plugin_global_shortcut::Builder::new()
                    .with_handler(|app, _shortcut, event| {
                        if event.state() == ShortcutState::Pressed {
                            let _ = app.emit("hotkey-toggle-mute", ());
                        }
                    })
                    .build(),
            );
    }

    builder
        .manage(RouterState::default())
        .setup(|app| {
            #[cfg(desktop)]
            {
                // Register default global shortcut Ctrl+Shift+M
                let _ = app.global_shortcut().register("CommandOrControl+Shift+M");

                // System Tray
                let show_i = MenuItem::with_id(app, "show", "Show SyncAll", true, None::<&str>)?;
                let toggle_i = MenuItem::with_id(app, "toggle", "Start / Stop Routing", true, None::<&str>)?;
                let quit_i = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
                let menu = Menu::with_items(app, &[&show_i, &toggle_i, &quit_i])?;

                let _tray = TrayIconBuilder::new()
                    .menu(&menu)
                    .tooltip("SyncAll")
                    .on_menu_event(|app, event| match event.id.as_ref() {
                        "show" => {
                            if let Some(win) = app.get_webview_window("main") {
                                let _ = win.show();
                                let _ = win.set_focus();
                            }
                        }
                        "toggle" => {
                            let _ = app.emit("tray-toggle-routing", ());
                        }
                        "quit" => {
                            app.exit(0);
                        }
                        _ => {}
                    })
                    .build(app)?;
            }

            start_hotplug_watcher(app.handle().clone());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            list_audio_devices,
            start_routing,
            stop_routing,
            update_output_params,
            set_master_params,
            set_buffer_preset,
            test_output,
            auto_sync_click,
            load_config,
            save_config,
            reset_config,
            get_config_path,
            open_config_folder,
            scan_bluetooth_devices,
            open_bluetooth_settings,
            open_sound_settings,
            open_external_url,
            set_mini_mode,
            copy_diagnostics,
        ])
        .run(tauri::generate_context!())
        .expect("error while running SyncAll");
}
