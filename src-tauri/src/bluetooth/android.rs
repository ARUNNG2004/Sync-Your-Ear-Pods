use super::{DiscoveryUpdate, EventSink};
use crate::devices::{
    merge_devices, normalize_address, type_from_class, BluetoothNode, DeviceEntry, DeviceSnapshot,
    EndpointNode, FoundDevice, RadioState,
};
use crate::mobile::call;
use serde::Deserialize;
use serde_json::{json, Value};
use std::thread;
use std::time::{Duration, Instant};

#[derive(Deserialize)]
struct RawSnapshot {
    radio: RadioState,
    nodes: Vec<BluetoothNode>,
    endpoints: Vec<EndpointNode>,
}

#[derive(Deserialize)]
struct RawDiscovery {
    scanning: bool,
    nodes: Vec<BluetoothNode>,
}

/// The app identifies devices by plain hex; Android wants `02:00:00:00:00:A1`.
fn android_address(id: &str) -> String {
    let hex = normalize_address(id).to_uppercase();
    hex.as_bytes()
        .chunks(2)
        .map(|pair| String::from_utf8_lossy(pair).into_owned())
        .collect::<Vec<_>>()
        .join(":")
}

fn classify(name: &str) -> &'static str {
    if name == "Phone speaker" {
        "int"
    } else {
        "ext"
    }
}

pub fn snapshot() -> Result<DeviceSnapshot, String> {
    let mut raw: RawSnapshot = call("snapshot", ())?;
    for node in &mut raw.nodes {
        node.address = normalize_address(&node.address);
    }
    Ok(DeviceSnapshot {
        radio: raw.radio,
        can_pair: true,
        // Android keeps connecting a paired headset to itself and its settings page.
        can_connect: false,
        devices: merge_devices(raw.nodes, raw.endpoints, classify),
    })
}

/// Turn the raw scan result into the list the app shows.
pub fn to_update(payload: Value) -> DiscoveryUpdate {
    let Ok(raw) = serde_json::from_value::<RawDiscovery>(payload) else {
        return DiscoveryUpdate::default();
    };
    let mut devices: Vec<FoundDevice> = raw
        .nodes
        .into_iter()
        .filter(|n| !n.name.trim().is_empty())
        .map(|n| {
            let device_type = type_from_class(n.class);
            FoundDevice {
                id: n.address.clone(),
                address: normalize_address(&n.address),
                name: n.name.trim().to_string(),
                device_type,
                can_play: device_type.plays_audio(),
            }
        })
        .collect();
    devices.sort_by(|a, b| b.can_play.cmp(&a.can_play).then_with(|| a.name.cmp(&b.name)));
    DiscoveryUpdate { scanning: raw.scanning, devices }
}

pub fn enable_radio() -> Result<(), String> {
    call("enableBluetooth", ())
}

/// Results arrive as `bluetooth-discovery` events from the plugin, not through the sink.
pub fn start_discovery(_sink: EventSink) -> Result<(), String> {
    call("startScan", ())
}

pub fn stop_discovery() {
    let _: Result<(), String> = call("stopScan", ());
}

pub fn pair(id: &str, _sink: EventSink) -> Result<DeviceEntry, String> {
    call::<()>("pair", json!({ "id": android_address(id) }))?;
    let address = normalize_address(id);
    let started = Instant::now();
    loop {
        let entry = snapshot()?.devices.into_iter().find(|d| d.id == address);
        match entry {
            Some(d) if d.output_id.is_some() || !d.can_play => return Ok(d),
            // Paired, but the headset has not connected its audio yet.
            Some(d) if started.elapsed() > Duration::from_secs(10) => return Ok(d),
            None if started.elapsed() > Duration::from_secs(10) => {
                return Err("The device was paired but is not listed yet. Refresh the list.".into())
            }
            _ => thread::sleep(Duration::from_millis(500)),
        }
    }
}

/// Android shows its own PIN prompt.
pub fn answer_pairing(_accept: bool, _pin: String) {}

pub fn connect(_address: &str) -> Result<(), String> {
    crate::os_settings::open_bluetooth()
}

pub fn disconnect(_address: &str) -> Result<(), String> {
    crate::os_settings::open_bluetooth()
}

pub fn remove(address: &str) -> Result<(), String> {
    call("forget", json!({ "id": android_address(address) }))
}
