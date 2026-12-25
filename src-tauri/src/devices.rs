//! One entry per physical device.
//!
//! The OS describes a single pair of headphones several times: a Bluetooth node, a stereo
//! output, a hands-free output, a microphone, and sometimes a Bluetooth LE twin. This module
//! folds those back into the one device the user actually owns.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DeviceType {
    Headphones,
    Speaker,
    Tv,
    Phone,
    Computer,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Transport {
    Bluetooth,
    Wired,
    BuiltIn,
    Virtual,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[allow(dead_code)] // each platform reports only the states it can detect
pub enum RadioState {
    On,
    Off,
    Missing,
    /// The app has not been granted the Bluetooth permission yet (mobile).
    NeedsPermission,
    Unknown,
}

/// A device that is paired with, plugged into, or built into this computer or phone.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceEntry {
    pub id: String,
    pub name: String,
    pub device_type: DeviceType,
    pub transport: Transport,
    pub connected: bool,
    pub can_play: bool,
    /// Router output to play through. `None` until the device is ready for audio.
    pub output_id: Option<String>,
}

/// A nearby device in pairing mode that is not paired yet.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FoundDevice {
    pub id: String,
    pub address: String,
    pub name: String,
    pub device_type: DeviceType,
    pub can_play: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceSnapshot {
    pub radio: RadioState,
    /// Whether this platform can find and pair devices without leaving the app.
    pub can_pair: bool,
    /// Whether this platform lets an app connect and disconnect paired devices.
    pub can_connect: bool,
    pub devices: Vec<DeviceEntry>,
}

/// A paired Bluetooth device as the OS reports it.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BluetoothNode {
    pub address: String,
    pub container: Option<String>,
    pub name: String,
    pub class: Option<(u32, u32)>,
    pub connected: bool,
    pub low_energy: bool,
}

/// A playback endpoint as the OS reports it.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EndpointNode {
    pub id: String,
    pub name: String,
    pub container: Option<String>,
    pub active: bool,
    pub bluetooth: bool,
    pub hands_free: bool,
}

/// Map a Bluetooth class of device to a type. Major 4 is audio/video.
pub fn type_from_class(class: Option<(u32, u32)>) -> DeviceType {
    match class {
        Some((1, _)) => DeviceType::Computer,
        Some((2, _)) => DeviceType::Phone,
        Some((4, 5 | 7 | 8 | 10)) => DeviceType::Speaker,
        Some((4, 9 | 11 | 14 | 15)) => DeviceType::Tv,
        Some((4, 4 | 12 | 13 | 18)) => DeviceType::Other, // microphones, cameras, toys
        Some((4, _)) => DeviceType::Headphones,
        _ => DeviceType::Other,
    }
}

impl DeviceType {
    pub fn plays_audio(self) -> bool {
        matches!(self, Self::Headphones | Self::Speaker | Self::Tv)
    }
}

/// Keep only the hex digits of a Bluetooth address, in lower case.
pub fn normalize_address(raw: &str) -> String {
    raw.chars()
        .filter(char::is_ascii_hexdigit)
        .collect::<String>()
        .to_ascii_lowercase()
}

/// Windows gives every node of one physical device the same container id.
pub fn belongs_to(endpoint: &EndpointNode, node: &BluetoothNode) -> bool {
    matches!((&endpoint.container, &node.container), (Some(e), Some(n)) if e.eq_ignore_ascii_case(n))
}

fn same_device(a: &BluetoothNode, b: &BluetoothNode) -> bool {
    a.address == b.address
        || matches!((&a.container, &b.container), (Some(x), Some(y)) if x.eq_ignore_ascii_case(y))
        // Two headsets of the same model share a name, so a name match only counts between the
        // classic and LE halves of one device (LE halves may use a random address).
        || (a.low_energy != b.low_energy && a.name.eq_ignore_ascii_case(&b.name))
}

/// Fold Bluetooth nodes and playback endpoints into one entry per physical device.
pub fn merge_devices(
    mut nodes: Vec<BluetoothNode>,
    endpoints: Vec<EndpointNode>,
    classify: impl Fn(&str) -> &'static str,
) -> Vec<DeviceEntry> {
    // Classic first, so it stays the identity and LE twins fold into it.
    nodes.sort_by_key(|n| n.low_energy);
    let mut physical: Vec<BluetoothNode> = Vec::new();
    for node in nodes {
        if node.name.trim().is_empty() {
            continue;
        }
        match physical.iter_mut().find(|p| same_device(p, &node)) {
            Some(existing) => {
                existing.connected |= node.connected;
                existing.class = existing.class.or(node.class);
            }
            None => physical.push(node),
        }
    }

    let mut entries = Vec::new();
    let mut claimed = vec![false; endpoints.len()];
    for node in &physical {
        let mut best: Option<&EndpointNode> = None;
        let mut has_endpoint = false;
        for (i, ep) in endpoints.iter().enumerate() {
            if !belongs_to(ep, node) {
                continue;
            }
            claimed[i] = true;
            has_endpoint = true;
            // Prefer the stereo output over the low-quality hands-free one.
            if ep.active && best.map_or(true, |b| b.hands_free && !ep.hands_free) {
                best = Some(ep);
            }
        }
        let mut device_type = type_from_class(node.class);
        if device_type == DeviceType::Other && has_endpoint {
            device_type = DeviceType::Headphones;
        }
        entries.push(DeviceEntry {
            id: node.address.clone(),
            name: node.name.trim().to_string(),
            device_type,
            transport: Transport::Bluetooth,
            connected: node.connected || best.is_some(),
            can_play: has_endpoint || device_type.plays_audio(),
            output_id: best.map(|b| b.id.clone()),
        });
    }

    for (ep, _) in endpoints.iter().zip(&claimed).filter(|(ep, claimed)| ep.active && !**claimed) {
        let transport = match classify(&ep.name) {
            _ if ep.bluetooth => Transport::Bluetooth,
            "virt" => Transport::Virtual,
            "int" => Transport::BuiltIn,
            "bt" => Transport::Bluetooth,
            _ => Transport::Wired,
        };
        let low = ep.name.to_lowercase();
        let is_headphones = ["headphone", "headset", "earphone", "earpod", "airpod", "buds"]
            .iter()
            .any(|k| low.contains(k));
        entries.push(DeviceEntry {
            id: ep.id.clone(),
            name: ep.name.clone(),
            device_type: if is_headphones { DeviceType::Headphones } else { DeviceType::Speaker },
            transport,
            connected: true,
            can_play: true,
            output_id: Some(ep.id.clone()),
        });
    }

    entries.sort_by(|a, b| {
        (b.connected, b.can_play)
            .cmp(&(a.connected, a.can_play))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.id.cmp(&b.id))
    });
    entries
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::classify_device;

    const PC: &str = "{00000000-0000-0000-ffff-ffffffffffff}";
    const AIR: &str = "{aaaaaaaa-0000-0000-0000-000000000001}";
    const ROCK: &str = "{aaaaaaaa-0000-0000-0000-000000000002}";

    fn bt(
        address: &str,
        container: &str,
        name: &str,
        class: (u32, u32),
        connected: bool,
    ) -> BluetoothNode {
        BluetoothNode {
            address: address.into(),
            container: Some(container.into()),
            name: name.into(),
            class: Some(class),
            connected,
            low_energy: false,
        }
    }

    fn ep(id: &str, name: &str, container: &str, active: bool) -> EndpointNode {
        EndpointNode {
            id: id.into(),
            name: name.into(),
            // Windows is not consistent about the case of these ids.
            container: Some(container.to_uppercase()),
            active,
            bluetooth: container == AIR || container == ROCK,
            hands_free: name.contains("Hands-Free"),
        }
    }

    /// The device list from the original bug report: 15 rows for 6 real devices.
    fn reported_setup(airdopes_on: bool) -> Vec<DeviceEntry> {
        let mut phone_le = bt("0200000000c2", "{1111}", "iQOO Z10x 5G", (0, 0), false);
        phone_le.low_energy = true;
        phone_le.class = None;
        merge_devices(
            vec![
                phone_le,
                bt("0200000000a1", AIR, "Airdopes 113", (4, 1), airdopes_on),
                bt("0200000000b1", ROCK, "Rockerz 551ANC", (4, 1), false),
                bt("0200000000c1", "{2222}", "iQOO Z10x 5G", (2, 3), false),
            ],
            vec![
                ep("asus", "AI Noise-cancelling Output (ASUS Utility)", "{aaaa}", true),
                ep("air-hfp", "Headset (Airdopes 113 Hands-Free)", AIR, airdopes_on),
                ep("air-a2dp", "Headphones (Airdopes 113)", AIR, airdopes_on),
                ep("rock-a2dp", "Headphones (Rockerz 551ANC)", ROCK, false),
                ep("rock-hfp", "Headset (Rockerz 551ANC Hands-Free)", ROCK, false),
                ep("earpods", "Headset (EarPods)", "{bbbb}", true),
                ep("speakers", "Speakers (Realtek(R) Audio)", PC, true),
            ],
            classify_device,
        )
    }

    #[test]
    fn lists_each_physical_device_once() {
        let mut names: Vec<_> = reported_setup(false).into_iter().map(|d| d.name).collect();
        names.sort();
        assert_eq!(
            names,
            [
                "AI Noise-cancelling Output (ASUS Utility)",
                "Airdopes 113",
                "Headset (EarPods)",
                "Rockerz 551ANC",
                "Speakers (Realtek(R) Audio)",
                "iQOO Z10x 5G",
            ]
        );
    }

    #[test]
    fn paired_but_switched_off_is_not_connected() {
        let list = reported_setup(false);
        let air = list.iter().find(|d| d.name == "Airdopes 113").unwrap();
        assert!(!air.connected && air.can_play && air.output_id.is_none());
        let phone = list.iter().find(|d| d.name == "iQOO Z10x 5G").unwrap();
        assert_eq!(phone.device_type, DeviceType::Phone);
        assert!(!phone.can_play);
    }

    #[test]
    fn connected_headset_plays_through_the_stereo_output() {
        let list = reported_setup(true);
        let air = list.iter().find(|d| d.name == "Airdopes 113").unwrap();
        assert!(air.connected);
        assert_eq!(air.output_id.as_deref(), Some("air-a2dp"));
    }

    #[test]
    fn two_headsets_of_the_same_model_stay_separate() {
        let list = merge_devices(
            vec![
                bt("0200000000a1", AIR, "Airdopes 113", (4, 1), true),
                bt("0200000000a2", ROCK, "Airdopes 113", (4, 1), true),
            ],
            vec![
                ep("a", "Headphones (Airdopes 113)", AIR, true),
                ep("b", "Headphones (Airdopes 113)", ROCK, true),
            ],
            classify_device,
        );
        let mut outputs: Vec<_> = list.iter().filter_map(|d| d.output_id.as_deref()).collect();
        outputs.sort();
        assert_eq!(outputs, ["a", "b"]);
    }

    #[test]
    fn normalizes_addresses() {
        assert_eq!(normalize_address("02:00:00:00:00:A1"), "0200000000a1");
    }
}
