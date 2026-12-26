mod audio;
mod bluetooth;
mod config;
mod devices;
mod dsp;
#[cfg(target_os = "android")]
mod mobile;
mod os_settings;

use audio::{
    list_devices, start_routing as start_audio_routing, stop_routing as stop_audio_routing,
    test_output as run_test_output, DeviceInventory, OutputParams, RouterState,
};
use bluetooth::{BluetoothEvent, EventSink};
use config::{migrate_config, AppConfig, BufferPreset, OutputRowConfig};
use devices::{DeviceEntry, DeviceSnapshot};
use dsp::ChannelMode;
use std::fs;
use std::path::PathBuf;
#[cfg(desktop)]
use std::process::Command;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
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

// Device calls can take a while, so they run off the UI thread: `(async)` for quick ones,
// `blocking` for those that wait on a device or the user.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(work).await.map_err(|e| e.to_string())?
}

#[tauri::command(async)]
fn list_audio_devices() -> Result<DeviceInventory, String> {
    list_devices()
}

#[tauri::command]
async fn start_routing(
    app: AppHandle,
    source_id: String,
    outputs: Vec<OutputRowConfig>,
) -> Result<(), String> {
    blocking(move || {
        let state = app.state::<RouterState>();
        state.log(&format!(
            "Start routing: src={source_id}, outputs={}",
            outputs.len()
        ));
        start_audio_routing(app.clone(), &state, source_id, outputs)
    })
    .await
}

#[tauri::command(async)]
fn stop_routing(state: State<'_, RouterState>) {
    state.log("Stop routing");
    stop_audio_routing(&state);
}

#[tauri::command(async)]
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
    let params = OutputParams {
        enabled,
        volume,
        muted,
        delay_ms,
        bass_db,
        treble_db,
        channel_mode,
    };
    #[cfg(target_os = "android")]
    mobile::update_output(&row_uid, &params)?;
    state.params.lock().map_err(|_| "Lock poisoned")?.insert(row_uid, params);
    Ok(())
}

#[tauri::command(async)]
fn set_master_params(
    state: State<'_, RouterState>,
    volume: f32,
    muted: bool,
) -> Result<(), String> {
    state
        .master_volume
        .store(volume.to_bits(), Ordering::Relaxed);
    state.master_muted.store(muted, Ordering::Relaxed);
    #[cfg(target_os = "android")]
    mobile::update_master(volume, muted)?;
    Ok(())
}

#[tauri::command]
fn set_buffer_preset(state: State<'_, RouterState>, preset: BufferPreset) -> Result<(), String> {
    if let Ok(mut guard) = state.buffer_preset.lock() {
        *guard = preset;
    }
    Ok(())
}

#[tauri::command(async)]
fn test_output(device_id: String) -> Result<(), String> {
    run_test_output(device_id)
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

/// Bluetooth devices this run of the app connected. They are disconnected again on exit; devices
/// that were connected before stay as they are.
#[derive(Default)]
struct ConnectedByApp(Mutex<Vec<String>>);

impl ConnectedByApp {
    fn add(&self, id: &str) {
        let mut ids = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if !ids.iter().any(|known| known == id) {
            ids.push(id.to_string());
        }
    }

    fn forget(&self, id: &str) {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).retain(|known| known != id);
    }

    fn take(&self) -> Vec<String> {
        std::mem::take(&mut *self.0.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

/// Leave the system as it was before the app opened.
fn restore_system(app: &AppHandle) {
    stop_audio_routing(&app.state::<RouterState>());
    // Own threads: the Bluetooth calls need another COM mode than the UI thread has.
    let workers: Vec<_> = app
        .state::<ConnectedByApp>()
        .take()
        .into_iter()
        .map(|id| std::thread::spawn(move || bluetooth::disconnect(&id)))
        .collect();
    for worker in workers {
        let _ = worker.join();
    }
}

fn bluetooth_events(app: &AppHandle) -> EventSink {
    let app = app.clone();
    Arc::new(move |event| {
        let _ = match event {
            BluetoothEvent::Discovery(update) => app.emit("bluetooth-discovery", update),
            BluetoothEvent::PairingRequest(request) => app.emit("bluetooth-pairing", request),
        };
    })
}

#[tauri::command]
async fn list_known_devices() -> Result<DeviceSnapshot, String> {
    blocking(bluetooth::snapshot).await
}

#[tauri::command]
async fn enable_bluetooth() -> Result<(), String> {
    blocking(bluetooth::enable_radio).await
}

#[tauri::command]
async fn start_bluetooth_discovery(app: AppHandle) -> Result<(), String> {
    blocking(move || bluetooth::start_discovery(bluetooth_events(&app))).await
}

#[tauri::command(async)]
fn stop_bluetooth_discovery() {
    bluetooth::stop_discovery();
}

#[tauri::command]
async fn pair_bluetooth_device(app: AppHandle, id: String) -> Result<DeviceEntry, String> {
    blocking(move || {
        let device = bluetooth::pair(&id, bluetooth_events(&app))?;
        if cfg!(target_os = "windows") {
            app.state::<ConnectedByApp>().add(&device.id);
        }
        Ok(device)
    })
    .await
}

#[tauri::command(async)]
fn answer_bluetooth_pairing(accept: bool, pin: String) {
    bluetooth::answer_pairing(accept, pin);
}

#[tauri::command]
async fn connect_bluetooth_device(app: AppHandle, id: String) -> Result<(), String> {
    blocking(move || {
        let already = cfg!(target_os = "windows")
            && bluetooth::snapshot()?.devices.iter().any(|d| d.id == id && d.output_id.is_some());
        bluetooth::connect(&id)?;
        if cfg!(target_os = "windows") && !already {
            app.state::<ConnectedByApp>().add(&id);
        }
        Ok(())
    })
    .await
}

#[tauri::command]
async fn disconnect_bluetooth_device(app: AppHandle, id: String) -> Result<(), String> {
    blocking(move || {
        bluetooth::disconnect(&id)?;
        app.state::<ConnectedByApp>().forget(&id);
        Ok(())
    })
    .await
}

#[tauri::command]
async fn remove_bluetooth_device(app: AppHandle, id: String) -> Result<(), String> {
    blocking(move || {
        bluetooth::remove(&id)?;
        app.state::<ConnectedByApp>().forget(&id);
        Ok(())
    })
    .await
}

#[tauri::command(async)]
fn open_bluetooth_settings() -> Result<(), String> {
    os_settings::open_bluetooth()
}

#[tauri::command(async)]
fn open_sound_settings() -> Result<(), String> {
    os_settings::open_sound()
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
    #[cfg(mobile)]
    let _ = url;
    Ok(())
}

/// Match the phone's status and navigation bars to the app theme. Desktop has none.
#[tauri::command(async)]
fn set_system_bars(color: String, dark: bool) -> Result<(), String> {
    #[cfg(target_os = "android")]
    return mobile::set_system_bars(&color, dark);
    #[cfg(not(target_os = "android"))]
    {
        let _ = (color, dark);
        Ok(())
    }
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

#[tauri::command(async)]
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
        "SyncAll v{}\nOS: {}\nConfig: {}\nSources: {}\nOutputs: {}\n\nRecent Logs:\n{}",
        env!("CARGO_PKG_VERSION"),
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

    #[cfg(target_os = "android")]
    {
        builder = builder.plugin(mobile::init());
    }

    builder
        .manage(RouterState::default())
        .manage(ConnectedByApp::default())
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

            #[cfg(target_os = "android")]
            let _ = app;
            #[cfg(not(target_os = "android"))]
            audio::start_hotplug_watcher(app.handle().clone());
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
            list_known_devices,
            enable_bluetooth,
            start_bluetooth_discovery,
            stop_bluetooth_discovery,
            pair_bluetooth_device,
            answer_bluetooth_pairing,
            connect_bluetooth_device,
            disconnect_bluetooth_device,
            remove_bluetooth_device,
            open_bluetooth_settings,
            open_sound_settings,
            open_external_url,
            set_mini_mode,
            set_system_bars,
            copy_diagnostics,
        ])
        .build(tauri::generate_context!())
        .expect("error while running SyncAll")
        .run(|app, event| {
            if let tauri::RunEvent::Exit = event {
                restore_system(app);
            }
        });
}
