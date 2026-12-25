//! Bridge to the Kotlin code in `android/`. Empty on every other platform.
#![cfg(target_os = "android")]

use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::sync::OnceLock;
use tauri::{
    ipc::{Channel, InvokeResponseBody},
    plugin::{Builder, PluginHandle, TauriPlugin},
    AppHandle, Wry,
};

static HANDLE: OnceLock<PluginHandle<Wry>> = OnceLock::new();

/// Something that happened on the Kotlin side.
#[derive(Debug, Deserialize)]
pub struct Event {
    pub name: String,
    #[serde(default)]
    pub payload: serde_json::Value,
}

#[derive(Serialize)]
struct EventHandler {
    handler: Channel,
}

/// Run a Kotlin command and wait for its answer. Do not call this from the UI thread.
pub fn call<T: DeserializeOwned>(command: &str, payload: impl Serialize) -> Result<T, String> {
    HANDLE
        .get()
        .ok_or("The app is still starting")?
        .run_mobile_plugin(command, payload)
        .map_err(|e| e.to_string())
}

/// `on_event` runs on a Kotlin thread, so it must not use [`call`] directly.
pub fn init(on_event: fn(&AppHandle, Event)) -> TauriPlugin<Wry> {
    Builder::new("syncall-mobile")
        .setup(move |app, api| {
            let handle = api.register_android_plugin("com.syncall.mobile", "DevicePlugin")?;
            let app = app.clone();
            handle.run_mobile_plugin::<()>(
                "setEventHandler",
                EventHandler {
                    handler: Channel::new(move |body| {
                        if let InvokeResponseBody::Json(json) = body {
                            if let Ok(event) = serde_json::from_str(&json) {
                                on_event(&app, event);
                            }
                        }
                        Ok(())
                    }),
                },
            )?;
            let _ = HANDLE.set(handle);
            Ok(())
        })
        .build()
}
