use crate::dsp::ChannelMode;
use serde::{Deserialize, Serialize};

pub const CURRENT_SCHEMA_VERSION: u32 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum BufferPreset {
    Low,
    #[default]
    Balanced,
    Stable,
}

impl BufferPreset {
    pub fn duration_hns(self) -> i64 {
        match self {
            BufferPreset::Low => 150_000,      // 15 ms
            BufferPreset::Balanced => 300_000, // 30 ms
            BufferPreset::Stable => 600_000,   // 60 ms
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OutputRowConfig {
    pub uid: String,
    pub device_id: String,
    pub device_name: String,
    pub enabled: bool,
    pub volume: f32,
    pub muted: bool,
    #[serde(default)]
    pub delay_ms: u32,
    #[serde(default)]
    pub bass_db: f32,
    #[serde(default)]
    pub treble_db: f32,
    #[serde(default)]
    pub channel_mode: ChannelMode,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PresetProfile {
    pub name: String,
    pub source_id: String,
    pub source_name: String,
    pub outputs: Vec<OutputRowConfig>,
    #[serde(default = "default_master_volume")]
    pub master_volume: f32,
}

fn default_master_volume() -> f32 {
    100.0
}

fn default_true() -> bool {
    true
}

fn default_theme() -> String {
    "dark".to_string()
}

fn default_accent() -> String {
    "#0078d4".to_string()
}

fn default_hotkey() -> String {
    "Ctrl+Shift+M".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppConfig {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    #[serde(default)]
    pub source_id: String,
    #[serde(default)]
    pub source_name: String,
    /// Windows: capture whatever device the system plays on, also when that changes.
    #[serde(default = "default_true")]
    pub follow_default_source: bool,
    #[serde(default)]
    pub outputs: Vec<OutputRowConfig>,
    #[serde(default)]
    pub include_internal: bool,
    #[serde(default)]
    pub include_virtual: bool,
    #[serde(default)]
    pub auto_start: bool,
    #[serde(default)]
    pub start_minimized: bool,
    #[serde(default)]
    pub launch_with_os: bool,
    #[serde(default = "default_master_volume")]
    pub master_volume: f32,
    #[serde(default)]
    pub master_muted: bool,
    #[serde(default)]
    pub buffer_preset: BufferPreset,
    #[serde(default = "default_theme")]
    pub theme: String,
    #[serde(default = "default_accent")]
    pub accent_color: String,
    #[serde(default = "default_hotkey")]
    pub global_hotkey: String,
    #[serde(default)]
    pub mini_mode: bool,
    #[serde(default = "default_view")]
    pub active_view: String,
    #[serde(default = "default_presets")]
    pub presets: Vec<PresetProfile>,
}

fn default_schema_version() -> u32 {
    CURRENT_SCHEMA_VERSION
}

fn default_view() -> String {
    "router".to_string()
}

fn default_presets() -> Vec<PresetProfile> {
    vec![
        PresetProfile {
            name: "Gaming".to_string(),
            source_id: String::new(),
            source_name: String::new(),
            outputs: vec![],
            master_volume: 100.0,
        },
        PresetProfile {
            name: "Party".to_string(),
            source_id: String::new(),
            source_name: String::new(),
            outputs: vec![],
            master_volume: 120.0,
        },
        PresetProfile {
            name: "Night".to_string(),
            source_id: String::new(),
            source_name: String::new(),
            outputs: vec![],
            master_volume: 65.0,
        },
    ]
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            schema_version: CURRENT_SCHEMA_VERSION,
            source_id: String::new(),
            source_name: String::new(),
            follow_default_source: true,
            outputs: vec![],
            include_internal: false,
            include_virtual: false,
            // Android asks for permission on every start, and macOS and Linux need a source first.
            auto_start: cfg!(target_os = "windows"),
            start_minimized: false,
            launch_with_os: false,
            master_volume: 100.0,
            master_muted: false,
            buffer_preset: BufferPreset::Balanced,
            theme: default_theme(),
            accent_color: default_accent(),
            global_hotkey: default_hotkey(),
            mini_mode: false,
            active_view: default_view(),
            presets: default_presets(),
        }
    }
}

/// Bring the JSON of an older version (also `soundsplit_config.json` / `pairo_config.json`) up to date.
pub fn migrate_config(raw: &str) -> Result<AppConfig, String> {
    let mut cfg: AppConfig =
        serde_json::from_str(raw).map_err(|e| format!("Parse config error: {e}"))?;
    if cfg.schema_version < CURRENT_SCHEMA_VERSION {
        // Before v3 the source was always a fixed device. Keep it only for virtual cables, which
        // are picked on purpose; any other goes silent once the system plays somewhere else.
        let source = cfg.source_name.trim_end_matches(" [Loopback]");
        cfg.follow_default_source = crate::audio::classify_device(source) != "virt";
        cfg.schema_version = CURRENT_SCHEMA_VERSION;
        if cfg.presets.is_empty() {
            cfg.presets = default_presets();
        }
    }
    Ok(cfg)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrates_v1_config_without_new_fields() {
        let v1_json = r#"{
            "sourceId": "dev-1",
            "sourceName": "Headphones [Loopback]",
            "outputs": [
                {
                    "uid": "row-1",
                    "deviceId": "dev-2",
                    "deviceName": "Airdopes 113",
                    "enabled": true,
                    "volume": 100.0,
                    "muted": false
                }
            ],
            "includeInternal": false,
            "includeVirtual": false,
            "autoStart": true,
            "activeView": "router",
            "pairedDevices": [{ "id": "x", "name": "Old entry" }]
        }"#;
        let migrated = migrate_config(v1_json).expect("migration should succeed");
        assert_eq!(migrated.schema_version, CURRENT_SCHEMA_VERSION);
        assert_eq!(migrated.master_volume, 100.0);
        assert_eq!(migrated.outputs[0].delay_ms, 0);
        assert_eq!(migrated.presets.len(), 3);
    }

    #[test]
    fn old_configs_follow_the_system_default_unless_the_source_is_virtual() {
        let follows = |version: u32, name: &str, extra: &str| {
            let raw = format!(r#"{{"schemaVersion": {version}, "sourceName": "{name}"{extra}}}"#);
            migrate_config(&raw).unwrap().follow_default_source
        };
        assert!(follows(2, "Speakers (Realtek(R) Audio) [Loopback]", ""));
        assert!(!follows(2, "CABLE Input (VB-Cable) [Loopback]", ""));
        assert!(!follows(3, "Speakers (Realtek(R) Audio) [Loopback]", r#", "followDefaultSource": false"#));
    }
}
