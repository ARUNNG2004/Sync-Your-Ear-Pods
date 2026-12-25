//! Finding, pairing and connecting Bluetooth devices without leaving the app.
//!
//! Every platform exposes the same functions. All of them block, so call them off the UI thread.

use crate::devices::FoundDevice;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[cfg(target_os = "windows")]
#[path = "windows.rs"]
mod platform;
#[cfg(target_os = "android")]
#[path = "android.rs"]
mod platform;
#[cfg(not(any(target_os = "windows", target_os = "android")))]
#[path = "unix.rs"]
mod platform;

pub use platform::*;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveryUpdate {
    pub scanning: bool,
    pub devices: Vec<FoundDevice>,
}

/// A device wants the user to compare, type or read out a PIN.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairingRequest {
    pub name: String,
    /// `confirm` (same PIN on both?), `enter` (type the device's PIN) or `display` (type on device).
    pub kind: String,
    pub pin: String,
}

#[derive(Debug, Clone)]
#[allow(dead_code)] // platforms without in-app pairing never emit these
pub enum BluetoothEvent {
    Discovery(DiscoveryUpdate),
    PairingRequest(PairingRequest),
}

pub type EventSink = Arc<dyn Fn(BluetoothEvent) + Send + Sync>;
