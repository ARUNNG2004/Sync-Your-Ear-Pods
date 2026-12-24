use serde::Serialize;
use std::process::Command;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BluetoothDeviceEntry {
    pub name: String,
    pub category: String,
    pub connected: bool,
}

pub trait DeviceScanner {
    fn scan(&self) -> Vec<BluetoothDeviceEntry>;
    fn open_bluetooth_settings(&self) -> Result<(), String>;
    fn open_sound_settings(&self) -> Result<(), String>;
}

pub struct OsDeviceScanner;

#[cfg(target_os = "windows")]
impl DeviceScanner for OsDeviceScanner {
    fn scan(&self) -> Vec<BluetoothDeviceEntry> {
        use std::os::windows::process::CommandExt;
        let ps = "$eps = Get-PnpDevice -Class AudioEndpoint -ErrorAction SilentlyContinue | \
            Select-Object FriendlyName, @{N='Category';E={'Audio Output'}}, Status; \
            $bt = Get-PnpDevice -Class Bluetooth -ErrorAction SilentlyContinue | \
            Where-Object { $_.FriendlyName -and $_.FriendlyName -notmatch 'Enumerator|Adapter|Radio|Transport|Service|Protocol|Avrcp|Hands-Free|Device Identification|LE ' } | \
            Select-Object FriendlyName, @{N='Category';E={'Bluetooth Device'}}, Status; \
            @($eps) + @($bt) | ConvertTo-Json -Compress";

        let out = Command::new("powershell")
            .args(["-NoProfile", "-Command", ps])
            .creation_flags(0x08000000)
            .output();

        let mut list = Vec::new();
        if let Ok(res) = out {
            let text = String::from_utf8_lossy(&res.stdout).trim().to_string();
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(&text) {
                let arr = match val {
                    serde_json::Value::Array(a) => a,
                    obj @ serde_json::Value::Object(_) => vec![obj],
                    _ => vec![],
                };
                let mut seen = std::collections::HashSet::new();
                for item in arr {
                    let name = item
                        .get("FriendlyName")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .trim()
                        .to_string();
                    let category = item
                        .get("Category")
                        .and_then(|v| v.as_str())
                        .unwrap_or("Device")
                        .to_string();
                    let connected = item
                        .get("Status")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .eq_ignore_ascii_case("OK");
                    if !name.is_empty() && seen.insert((name.clone(), category.clone())) {
                        list.push(BluetoothDeviceEntry {
                            name,
                            category,
                            connected,
                        });
                    }
                }
                list.sort_by(|a, b| b.connected.cmp(&a.connected).then(a.name.cmp(&b.name)));
            }
        }
        list
    }

    fn open_bluetooth_settings(&self) -> Result<(), String> {
        use std::os::windows::process::CommandExt;
        Command::new("cmd")
            .args(["/C", "start", "", "ms-settings:bluetooth"])
            .creation_flags(0x08000000)
            .spawn()
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    fn open_sound_settings(&self) -> Result<(), String> {
        use std::os::windows::process::CommandExt;
        Command::new("cmd")
            .args(["/C", "start", "", "ms-settings:sound"])
            .creation_flags(0x08000000)
            .spawn()
            .map_err(|e| e.to_string())?;
        Ok(())
    }
}

#[cfg(target_os = "macos")]
impl DeviceScanner for OsDeviceScanner {
    fn scan(&self) -> Vec<BluetoothDeviceEntry> {
        let mut list = Vec::new();
        if let Ok(res) = Command::new("system_profiler")
            .args(["SPBluetoothDataType", "-json"])
            .output()
        {
            if let Ok(val) = serde_json::from_slice::<serde_json::Value>(&res.stdout) {
                if let Some(arr) = val.get("SPBluetoothDataType").and_then(|v| v.as_array()) {
                    for entry in arr {
                        for (key, connected) in [("device_connected", true), ("device_not_connected", false)] {
                            if let Some(devs) = entry.get(key).and_then(|v| v.as_array()) {
                                for d in devs {
                                    if let Some(obj) = d.as_object() {
                                        for (name, _) in obj {
                                            list.push(BluetoothDeviceEntry {
                                                name: name.clone(),
                                                category: "Bluetooth Device".to_string(),
                                                connected,
                                            });
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        list
    }

    fn open_bluetooth_settings(&self) -> Result<(), String> {
        Command::new("open")
            .arg("x-apple.systempreferences:com.apple.BluetoothSettings")
            .spawn()
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    fn open_sound_settings(&self) -> Result<(), String> {
        Command::new("open")
            .arg("x-apple.systempreferences:com.apple.Sound-Settings.extension")
            .spawn()
            .map_err(|e| e.to_string())?;
        Ok(())
    }
}

#[cfg(target_os = "linux")]
impl DeviceScanner for OsDeviceScanner {
    fn scan(&self) -> Vec<BluetoothDeviceEntry> {
        let mut list = Vec::new();
        if let Ok(res) = Command::new("bluetoothctl").arg("devices").output() {
            let text = String::from_utf8_lossy(&res.stdout);
            for line in text.lines() {
                if let Some(rest) = line.strip_prefix("Device ") {
                    let parts: Vec<&str> = rest.splitn(2, ' ').collect();
                    if parts.len() == 2 {
                        let mac = parts[0];
                        let name = parts[1].trim().to_string();
                        let connected = Command::new("bluetoothctl")
                            .args(["info", mac])
                            .output()
                            .map(|o| String::from_utf8_lossy(&o.stdout).contains("Connected: yes"))
                            .unwrap_or(false);
                        list.push(BluetoothDeviceEntry {
                            name,
                            category: "Bluetooth Device".to_string(),
                            connected,
                        });
                    }
                }
            }
        }
        list
    }

    fn open_bluetooth_settings(&self) -> Result<(), String> {
        let _ = Command::new("blueman-manager")
            .spawn()
            .or_else(|_| Command::new("gnome-control-center").arg("bluetooth").spawn());
        Ok(())
    }

    fn open_sound_settings(&self) -> Result<(), String> {
        let _ = Command::new("pavucontrol")
            .spawn()
            .or_else(|_| Command::new("gnome-control-center").arg("sound").spawn());
        Ok(())
    }
}

#[cfg(target_os = "android")]
impl DeviceScanner for OsDeviceScanner {
    fn scan(&self) -> Vec<BluetoothDeviceEntry> {
        Vec::new()
    }

    fn open_bluetooth_settings(&self) -> Result<(), String> {
        Ok(())
    }

    fn open_sound_settings(&self) -> Result<(), String> {
        Ok(())
    }
}
