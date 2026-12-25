//! macOS and Linux: list paired devices. Pairing still happens in the system settings there.

use super::EventSink;
use crate::audio::{classify_device, list_devices, lists_real_devices};
use crate::devices::{
    merge_devices, normalize_address, BluetoothNode, DeviceEntry, DeviceSnapshot, EndpointNode,
    RadioState,
};
use std::process::Command;

const UNSUPPORTED: &str = "Use the system Bluetooth settings on this computer";

#[cfg(target_os = "macos")]
fn paired_nodes() -> Vec<BluetoothNode> {
    let Ok(out) = Command::new("system_profiler").args(["SPBluetoothDataType", "-json"]).output()
    else {
        return Vec::new();
    };
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap_or_default();
    let mut nodes = Vec::new();
    for section in report["SPBluetoothDataType"].as_array().into_iter().flatten() {
        for (key, connected) in [("device_connected", true), ("device_not_connected", false)] {
            for device in section[key].as_array().into_iter().flatten() {
                for (name, info) in device.as_object().into_iter().flatten() {
                    let address = normalize_address(info["device_address"].as_str().unwrap_or(""));
                    let class = match info["device_minorType"].as_str().unwrap_or("") {
                        "Headphones" | "Headset" => Some((4, 6)),
                        "Speaker" => Some((4, 5)),
                        "Phone" => Some((2, 0)),
                        _ => None,
                    };
                    nodes.push(BluetoothNode {
                        address: if address.is_empty() { name.clone() } else { address },
                        name: name.clone(),
                        class,
                        connected,
                        ..Default::default()
                    });
                }
            }
        }
    }
    nodes
}

#[cfg(not(target_os = "macos"))]
fn paired_nodes() -> Vec<BluetoothNode> {
    let run = |args: &[&str]| {
        Command::new("bluetoothctl")
            .args(args)
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .unwrap_or_default()
    };
    run(&["devices"])
        .lines()
        .filter_map(|line| line.strip_prefix("Device ")?.split_once(' '))
        .map(|(mac, name)| {
            let info = run(&["info", mac]);
            let class = match info.lines().find_map(|l| l.trim().strip_prefix("Icon: ")) {
                Some("audio-headphones" | "audio-headset") => Some((4, 6)),
                Some("audio-card") => Some((4, 5)),
                Some("phone") => Some((2, 0)),
                Some("computer") => Some((1, 0)),
                _ => None,
            };
            BluetoothNode {
                address: normalize_address(mac),
                name: name.trim().to_string(),
                class,
                connected: info.contains("Connected: yes"),
                ..Default::default()
            }
        })
        .collect()
}

pub fn snapshot() -> Result<DeviceSnapshot, String> {
    let mut nodes = paired_nodes();
    for node in &mut nodes {
        node.container = Some(node.address.clone());
    }
    let show_all = lists_real_devices();
    let endpoints = list_devices()?
        .outputs
        .into_iter()
        .filter_map(|output| {
            // Linux puts the address in the id: "bluez_output.02_00_00_00_00_01.1".
            let id = normalize_address(&output.id);
            let owner = nodes
                .iter()
                .find(|n| output.kind == "bt" && id.contains(&n.address))
                .or_else(|| {
                    nodes.iter().find(|n| !n.name.is_empty() && output.name.contains(&n.name))
                });
            (owner.is_some() || show_all).then(|| EndpointNode {
                container: owner.map(|n| n.address.clone()),
                bluetooth: owner.is_some(),
                active: true,
                hands_free: output.is_hfp,
                id: output.id,
                name: output.name,
            })
        })
        .collect();
    Ok(DeviceSnapshot {
        radio: RadioState::Unknown,
        can_pair: false,
        can_connect: false,
        devices: merge_devices(nodes, endpoints, classify_device),
    })
}

pub fn enable_radio() -> Result<(), String> {
    Err(UNSUPPORTED.into())
}

pub fn start_discovery(_sink: EventSink) -> Result<(), String> {
    Err(UNSUPPORTED.into())
}

pub fn stop_discovery() {}

pub fn pair(_id: &str, _sink: EventSink) -> Result<DeviceEntry, String> {
    Err(UNSUPPORTED.into())
}

pub fn answer_pairing(_accept: bool, _pin: String) {}

/// Connecting happens in the system settings, so take the user there.
pub fn connect(_address: &str) -> Result<(), String> {
    crate::os_settings::open_bluetooth()
}

pub fn disconnect(_address: &str) -> Result<(), String> {
    Err(UNSUPPORTED.into())
}

pub fn remove(_address: &str) -> Result<(), String> {
    Err(UNSUPPORTED.into())
}
