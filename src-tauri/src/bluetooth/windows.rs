use super::{BluetoothEvent, DiscoveryUpdate, EventSink, PairingRequest};
use crate::audio::classify_device;
use crate::devices::{
    belongs_to, merge_devices, normalize_address, type_from_class, BluetoothNode,
    DeviceEntry, DeviceSnapshot, DeviceType, EndpointNode, FoundDevice, RadioState,
};
use std::collections::HashMap;
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use windows::core::{IInspectable, Interface, GUID, HSTRING, PCWSTR, PWSTR};
use windows::Devices::Bluetooth::{BluetoothDevice, BluetoothLEDevice};
use windows::Devices::Enumeration::{
    DeviceInformation, DeviceInformationCustomPairing, DeviceInformationKind,
    DeviceInformationUpdate, DevicePairingKinds, DevicePairingRequestedEventArgs,
    DevicePairingResultStatus, DeviceUnpairingResultStatus, DeviceWatcher,
};
use windows::Devices::Radios::{
    Radio, RadioAccessStatus, RadioKind, RadioState as WinRadioState,
};
use windows::Foundation::{IPropertyValue, TypedEventHandler};
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Media::Audio::{
    eRender, IDeviceTopology, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator, DEVICE_STATE,
    DEVICE_STATE_ACTIVE,
};
use windows::Win32::Media::KernelStreaming::{
    IKsControl, KSIDENTIFIER, KSIDENTIFIER_0, KSIDENTIFIER_0_0, KSPROPERTY_BTAUDIO,
    KSPROPERTY_ONESHOT_DISCONNECT, KSPROPERTY_ONESHOT_RECONNECT, KSPROPERTY_TYPE_GET,
    KSPROPSETID_BtAudio,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_ALL, COINIT_MULTITHREADED, STGM_READ,
};
use windows::Win32::System::Variant::{VT_CLSID, VT_LPWSTR};
use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
use windows_collections::IIterable;

const DEVICE_STATEMASK_ALL: DEVICE_STATE = DEVICE_STATE(0xF);
const FRIENDLY_NAME: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0),
    pid: 14,
};
const CONTAINER_ID: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x8c7ed206_3f8a_4827_b3ab_ae9e1faefc6c),
    pid: 2,
};

const PROP_ADDRESS: &str = "System.Devices.Aep.DeviceAddress";
const PROP_CONNECTED: &str = "System.Devices.Aep.IsConnected";
const PROP_CONTAINER: &str = "System.Devices.Aep.ContainerId";
const PROP_MAJOR: &str = "System.Devices.Aep.Bluetooth.Cod.Major";
const PROP_MINOR: &str = "System.Devices.Aep.Bluetooth.Cod.Minor";
const PROP_APPEARANCE: &str = "System.Devices.Aep.Bluetooth.Le.Appearance.Category";

/// How long a headset gets to start its audio output after pairing or connecting.
const AUDIO_READY_TIMEOUT: Duration = Duration::from_secs(20);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(12);

fn init_com() {
    // Repeat calls on the same thread are harmless; worker threads live as long as the app.
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
}

fn describe(e: windows::core::Error) -> String {
    let msg = e.message();
    if msg.trim().is_empty() {
        format!("Windows error {:#010x}", e.code().0)
    } else {
        msg.trim().to_string()
    }
}

// --- Playback endpoints -------------------------------------------------------------------------

/// Take ownership of a COM string.
unsafe fn take_string(p: PWSTR) -> String {
    let s = p.to_string().unwrap_or_default();
    CoTaskMemFree(Some(p.0 as *const _));
    s
}

fn read_string(store: &IPropertyStore, key: &PROPERTYKEY) -> Option<String> {
    unsafe {
        let value = store.GetValue(key).ok()?;
        let inner = &value.Anonymous.Anonymous;
        (inner.vt == VT_LPWSTR).then(|| inner.Anonymous.pwszVal.to_string().ok())?
    }
}

fn read_container(store: &IPropertyStore) -> Option<String> {
    unsafe {
        let value = store.GetValue(&CONTAINER_ID).ok()?;
        let inner = &value.Anonymous.Anonymous;
        if inner.vt != VT_CLSID || inner.Anonymous.puuid.is_null() {
            return None;
        }
        Some(format!("{{{:?}}}", *inner.Anonymous.puuid).to_lowercase())
    }
}

fn enumerator() -> windows::core::Result<IMMDeviceEnumerator> {
    init_com();
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
}

/// Id of the driver filter behind an endpoint. For Bluetooth it names the audio profile in use.
fn filter_id(device: &IMMDevice) -> windows::core::Result<String> {
    unsafe {
        let topology: IDeviceTopology = device.Activate(CLSCTX_ALL, None)?;
        Ok(take_string(topology.GetConnector(0)?.GetDeviceIdConnectedTo()?))
    }
}

fn each_render_endpoint(
    mut visit: impl FnMut(&IMMDeviceEnumerator, IMMDevice, EndpointNode),
) -> windows::core::Result<()> {
    let devices = enumerator()?;
    unsafe {
        let all = devices.EnumAudioEndpoints(eRender, DEVICE_STATEMASK_ALL)?;
        for i in 0..all.GetCount()? {
            let Ok(device) = all.Item(i) else { continue };
            let Ok(id) = device.GetId() else { continue };
            let id = take_string(id);
            let Ok(store) = device.OpenPropertyStore(STGM_READ) else { continue };
            let name = read_string(&store, &FRIENDLY_NAME).unwrap_or_default();
            let container = read_container(&store);
            let active = device.GetState().is_ok_and(|s| s == DEVICE_STATE_ACTIVE);
            // The driver path tells the profile in every Windows language, unlike the name.
            let filter = filter_id(&device).unwrap_or_default().to_lowercase();
            let hands_free = filter.contains("bthhfenum") || filter.contains("0000111e-");
            let bluetooth = hands_free || filter.contains("bthenum") || filter.contains("bthle");
            visit(
                &devices,
                device,
                EndpointNode { id, name, container, active, bluetooth, hands_free },
            );
        }
    }
    Ok(())
}

pub fn endpoints() -> Result<Vec<EndpointNode>, String> {
    let mut list = Vec::new();
    each_render_endpoint(|_, _, node| list.push(node)).map_err(describe)?;
    Ok(list)
}

// --- Paired devices -----------------------------------------------------------------------------

fn property_names(names: &[&str]) -> IIterable<HSTRING> {
    names.iter().map(|n| HSTRING::from(*n)).collect::<Vec<_>>().into()
}

fn all_properties() -> IIterable<HSTRING> {
    property_names(&[
        PROP_ADDRESS,
        PROP_CONNECTED,
        PROP_CONTAINER,
        PROP_MAJOR,
        PROP_MINOR,
        PROP_APPEARANCE,
    ])
}

fn property(info: &DeviceInformation, name: &str) -> Option<IPropertyValue> {
    let value: IInspectable = info.Properties().ok()?.Lookup(&HSTRING::from(name)).ok()?;
    value.cast().ok()
}

fn number(info: &DeviceInformation, name: &str) -> Option<u32> {
    let value = property(info, name)?;
    value.GetUInt32().ok().or_else(|| value.GetUInt16().ok().map(u32::from))
}

fn text(info: &DeviceInformation, name: &str) -> Option<String> {
    Some(property(info, name)?.GetString().ok()?.to_string())
}

fn device_class(info: &DeviceInformation) -> Option<(u32, u32)> {
    Some((number(info, PROP_MAJOR)?, number(info, PROP_MINOR).unwrap_or(0)))
}

fn paired_information(low_energy: bool) -> windows::core::Result<Vec<DeviceInformation>> {
    let selector = if low_energy {
        BluetoothLEDevice::GetDeviceSelectorFromPairingState(true)?
    } else {
        BluetoothDevice::GetDeviceSelectorFromPairingState(true)?
    };
    let found = DeviceInformation::FindAllAsyncWithKindAqsFilterAndAdditionalProperties(
        &selector,
        &all_properties(),
        DeviceInformationKind::AssociationEndpoint,
    )?
    .join()?;
    Ok(found.into_iter().collect())
}

fn to_node(info: &DeviceInformation, low_energy: bool) -> Option<BluetoothNode> {
    Some(BluetoothNode {
        address: normalize_address(&text(info, PROP_ADDRESS)?),
        container: property(info, PROP_CONTAINER)
            .and_then(|v| v.GetGuid().ok())
            .map(|g| format!("{{{g:?}}}").to_lowercase()),
        name: info.Name().ok()?.to_string(),
        class: device_class(info),
        connected: property(info, PROP_CONNECTED).is_some_and(|v| v.GetBoolean().unwrap_or(false)),
        low_energy,
    })
}

fn paired_nodes() -> Vec<BluetoothNode> {
    [false, true]
        .into_iter()
        .flat_map(|le| {
            paired_information(le)
                .unwrap_or_default()
                .iter()
                .filter_map(|info| to_node(info, le))
                .collect::<Vec<_>>()
        })
        .collect()
}

fn bluetooth_radio() -> Option<Radio> {
    Radio::GetRadiosAsync()
        .ok()?
        .join()
        .ok()?
        .into_iter()
        .find(|r| r.Kind().is_ok_and(|k| k == RadioKind::Bluetooth))
}

fn radio_state() -> RadioState {
    match bluetooth_radio().map(|r| r.State()) {
        None => RadioState::Missing,
        Some(Ok(WinRadioState::On)) => RadioState::On,
        Some(Ok(WinRadioState::Off | WinRadioState::Disabled)) => RadioState::Off,
        Some(_) => RadioState::Unknown,
    }
}

pub fn snapshot() -> Result<DeviceSnapshot, String> {
    init_com();
    Ok(DeviceSnapshot {
        radio: radio_state(),
        can_pair: true,
        can_connect: true,
        devices: merge_devices(paired_nodes(), endpoints()?, classify_device),
    })
}

pub fn enable_radio() -> Result<(), String> {
    init_com();
    let radio = bluetooth_radio().ok_or("This PC has no Bluetooth adapter")?;
    let allowed = Radio::RequestAccessAsync()
        .and_then(|op| op.join())
        .is_ok_and(|a| a == RadioAccessStatus::Allowed);
    if !allowed {
        return Err("Windows did not allow the app to turn on Bluetooth".into());
    }
    match radio.SetStateAsync(WinRadioState::On).and_then(|op| op.join()) {
        Ok(RadioAccessStatus::Allowed) => Ok(()),
        Ok(_) => Err("Windows refused to turn on Bluetooth".into()),
        Err(e) => Err(describe(e)),
    }
}

// --- Discovery ----------------------------------------------------------------------------------

#[derive(Default)]
struct Found {
    /// Keyed by the Windows device id; the flag marks the LE half of a device.
    infos: HashMap<String, (DeviceInformation, bool)>,
    active_watchers: usize,
    /// Signal-strength changes arrive constantly; only tell the UI when the list changes.
    last_sent: Option<DiscoveryUpdate>,
}

struct Session {
    watchers: Vec<DeviceWatcher>,
    found: Arc<Mutex<Found>>,
    sink: EventSink,
}

static SESSION: Mutex<Option<Session>> = Mutex::new(None);

fn to_found_device(id: &str, info: &DeviceInformation, low_energy: bool) -> Option<FoundDevice> {
    let name = info.Name().ok()?.to_string();
    if name.trim().is_empty() {
        return None;
    }
    let device_type = if low_energy {
        // Bluetooth appearance categories: 33 audio sink, 37 wearable audio device.
        match number(info, PROP_APPEARANCE) {
            Some(33) => DeviceType::Speaker,
            Some(37) => DeviceType::Headphones,
            _ => return None,
        }
    } else {
        type_from_class(device_class(info))
    };
    Some(FoundDevice {
        id: id.to_string(),
        address: normalize_address(&text(info, PROP_ADDRESS)?),
        name: name.trim().to_string(),
        device_type,
        can_play: device_type.plays_audio(),
    })
}

fn publish(found: &Mutex<Found>, sink: &EventSink) {
    let update = {
        let Ok(mut found) = found.lock() else { return };
        let mut by_address: HashMap<String, (FoundDevice, bool)> = HashMap::new();
        for (id, (info, le)) in &found.infos {
            let Some(device) = to_found_device(id, info, *le) else { continue };
            // A dual-mode headset answers twice. Pair its classic half: that one carries A2DP.
            match by_address.get(&device.address) {
                Some((_, false)) => {}
                _ => {
                    by_address.insert(device.address.clone(), (device, *le));
                }
            }
        }
        let mut devices: Vec<_> = by_address.into_values().map(|(d, _)| d).collect();
        devices.sort_by(|a, b| {
            b.can_play
                .cmp(&a.can_play)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                .then_with(|| a.address.cmp(&b.address))
        });
        let update = DiscoveryUpdate { scanning: found.active_watchers > 0, devices };
        if found.last_sent.as_ref() == Some(&update) {
            return;
        }
        found.last_sent = Some(update.clone());
        update
    };
    sink(BluetoothEvent::Discovery(update));
}

fn watch(
    low_energy: bool,
    found: &Arc<Mutex<Found>>,
    sink: &EventSink,
) -> windows::core::Result<DeviceWatcher> {
    let selector = if low_energy {
        BluetoothLEDevice::GetDeviceSelectorFromPairingState(false)?
    } else {
        BluetoothDevice::GetDeviceSelectorFromPairingState(false)?
    };
    let watcher = DeviceInformation::CreateWatcherWithKindAqsFilterAndAdditionalProperties(
        &selector,
        &all_properties(),
        DeviceInformationKind::AssociationEndpoint,
    )?;

    let (f, s) = (found.clone(), sink.clone());
    watcher.Added(&TypedEventHandler::new(
        move |_, info: windows::core::Ref<DeviceInformation>| {
            if let Some(info) = info.as_ref() {
                if let Ok(mut found) = f.lock() {
                    found.infos.insert(info.Id()?.to_string(), (info.clone(), low_energy));
                }
                publish(&f, &s);
            }
            Ok(())
        },
    ))?;
    let (f, s) = (found.clone(), sink.clone());
    watcher.Updated(&TypedEventHandler::new(
        move |_, update: windows::core::Ref<DeviceInformationUpdate>| {
            if let Some(update) = update.as_ref() {
                // Names often arrive after the device itself.
                if let Ok(found) = f.lock() {
                    if let Some((info, _)) = found.infos.get(&update.Id()?.to_string()) {
                        info.Update(update)?;
                    }
                }
                publish(&f, &s);
            }
            Ok(())
        },
    ))?;
    let (f, s) = (found.clone(), sink.clone());
    watcher.Removed(&TypedEventHandler::new(
        move |_, update: windows::core::Ref<DeviceInformationUpdate>| {
            if let Some(update) = update.as_ref() {
                if let Ok(mut found) = f.lock() {
                    found.infos.remove(&update.Id()?.to_string());
                }
                publish(&f, &s);
            }
            Ok(())
        },
    ))?;
    let (f, s) = (found.clone(), sink.clone());
    watcher.EnumerationCompleted(&TypedEventHandler::new(move |_, _| {
        if let Ok(mut found) = f.lock() {
            found.active_watchers = found.active_watchers.saturating_sub(1);
        }
        publish(&f, &s);
        Ok(())
    }))?;
    Ok(watcher)
}

pub fn start_discovery(sink: EventSink) -> Result<(), String> {
    init_com();
    stop_discovery();
    match radio_state() {
        RadioState::Missing => return Err("This PC has no Bluetooth adapter".into()),
        RadioState::Off => return Err("Bluetooth is turned off".into()),
        _ => {}
    }
    let found = Arc::new(Mutex::new(Found::default()));
    let watchers = [false, true]
        .into_iter()
        .map(|le| watch(le, &found, &sink))
        .collect::<windows::core::Result<Vec<_>>>()
        .map_err(describe)?;
    if let Ok(mut f) = found.lock() {
        f.active_watchers = watchers.len();
    }
    for watcher in &watchers {
        watcher.Start().map_err(describe)?;
    }
    publish(&found, &sink);
    if let Ok(mut session) = SESSION.lock() {
        *session = Some(Session { watchers, found, sink });
    }
    Ok(())
}

pub fn stop_discovery() {
    let Some(session) = SESSION.lock().ok().and_then(|mut s| s.take()) else {
        return;
    };
    for watcher in &session.watchers {
        let _ = watcher.Stop();
    }
    if let Ok(mut found) = session.found.lock() {
        found.active_watchers = 0;
    }
    publish(&session.found, &session.sink);
}

// --- Pairing ------------------------------------------------------------------------------------

/// Where the user's answer to a PIN prompt goes: `Some(pin)` accepts, `None` rejects.
static PIN_ANSWER: Mutex<Option<Sender<Option<String>>>> = Mutex::new(None);

pub fn answer_pairing(accept: bool, pin: String) {
    if let Some(tx) = PIN_ANSWER.lock().ok().and_then(|mut a| a.take()) {
        let _ = tx.send(accept.then_some(pin));
    }
}

fn ask_user(sink: &EventSink, request: PairingRequest) -> Option<String> {
    let (tx, rx) = channel();
    *PIN_ANSWER.lock().ok()? = Some(tx);
    sink(BluetoothEvent::PairingRequest(request));
    rx.recv_timeout(Duration::from_secs(45)).ok().flatten()
}

fn on_pairing_requested(
    args: &DevicePairingRequestedEventArgs,
    sink: &EventSink,
) -> windows::core::Result<()> {
    let name = args.DeviceInformation()?.Name()?.to_string();
    let pin = args.Pin().map(|p| p.to_string()).unwrap_or_default();
    let request = |kind: &str| PairingRequest { name: name.clone(), kind: kind.into(), pin: pin.clone() };
    match args.PairingKind()? {
        // The user already chose this exact device, so there is nothing left to confirm.
        DevicePairingKinds::ConfirmOnly => args.Accept(),
        DevicePairingKinds::DisplayPin => {
            sink(BluetoothEvent::PairingRequest(request("display")));
            args.Accept()
        }
        DevicePairingKinds::ConfirmPinMatch => match ask_user(sink, request("confirm")) {
            Some(_) => args.Accept(),
            None => Ok(()),
        },
        DevicePairingKinds::ProvidePin => match ask_user(sink, request("enter")) {
            Some(pin) => args.AcceptWithPin(&HSTRING::from(pin)),
            None => Ok(()),
        },
        _ => Ok(()),
    }
}

fn pairing_error(status: DevicePairingResultStatus, name: &str) -> String {
    match status {
        DevicePairingResultStatus::NotReadyToPair => {
            format!("{name} is not in pairing mode. Hold its pairing button until the light blinks, then try again.")
        }
        DevicePairingResultStatus::ConnectionRejected
        | DevicePairingResultStatus::RejectedByHandler
        | DevicePairingResultStatus::PairingCanceled => format!("Pairing with {name} was cancelled."),
        DevicePairingResultStatus::TooManyConnections => {
            format!("{name} is already connected to too many devices. Disconnect it from your phone first.")
        }
        DevicePairingResultStatus::AuthenticationTimeout
        | DevicePairingResultStatus::HardwareFailure => {
            format!("{name} did not answer. Keep it close and in pairing mode, then try again.")
        }
        DevicePairingResultStatus::AuthenticationFailure
        | DevicePairingResultStatus::InvalidCeremonyData => format!("The PIN for {name} was not accepted."),
        DevicePairingResultStatus::OperationAlreadyInProgress => {
            "Windows is still busy with another pairing. Wait a moment, then try again.".into()
        }
        DevicePairingResultStatus::AccessDenied => "Windows did not allow pairing.".into(),
        other => format!("Could not pair with {name} (Windows status {}).", other.0),
    }
}

/// Pair a device found by discovery, then wait until it can play audio.
pub fn pair(id: &str, sink: EventSink) -> Result<DeviceEntry, String> {
    init_com();
    // Scanning and pairing compete for the same radio.
    stop_discovery();

    let info = DeviceInformation::CreateFromIdAsyncWithKindAndAdditionalProperties(
        &HSTRING::from(id),
        &all_properties(),
        DeviceInformationKind::AssociationEndpoint,
    )
    .and_then(|op| op.join())
    .map_err(|_| "That device is no longer nearby. Scan again.".to_string())?;
    let name = info.Name().map(|n| n.to_string()).unwrap_or_else(|_| "The device".into());
    let address = text(&info, PROP_ADDRESS)
        .map(|a| normalize_address(&a))
        .ok_or("Windows did not report this device's address")?;

    let status = (|| {
        let custom = info.Pairing()?.Custom()?;
        let token = custom.PairingRequested(&TypedEventHandler::<
            DeviceInformationCustomPairing,
            DevicePairingRequestedEventArgs,
        >::new(move |_, args| match args.as_ref() {
            Some(args) => on_pairing_requested(args, &sink),
            None => Ok(()),
        }))?;
        let result = custom
            .PairAsync(
                DevicePairingKinds::ConfirmOnly
                    | DevicePairingKinds::DisplayPin
                    | DevicePairingKinds::ProvidePin
                    | DevicePairingKinds::ConfirmPinMatch,
            )
            .and_then(|op| op.join());
        let _ = custom.RemovePairingRequested(token);
        result?.Status()
    })()
    .map_err(describe)?;
    if !matches!(
        status,
        DevicePairingResultStatus::Paired | DevicePairingResultStatus::AlreadyPaired
    ) {
        return Err(pairing_error(status, &name));
    }

    // Windows installs the audio driver now and usually connects by itself; nudge it if not.
    if let Some(node) = paired_node(&address) {
        if type_from_class(node.class).plays_audio() {
            wait_for_audio(&node, AUDIO_READY_TIMEOUT, true);
        }
    }
    find_entry(&address)?.ok_or_else(|| format!("{name} was paired but is not listed yet. Refresh the list."))
}

// --- Connecting ---------------------------------------------------------------------------------

/// The paired device with this address. Its container id links it to its audio outputs.
fn paired_node(address: &str) -> Option<BluetoothNode> {
    paired_nodes().into_iter().find(|n| n.address == address)
}

/// Ask the Bluetooth audio driver to connect or disconnect. Returns how many profiles accepted.
fn request_audio(target: &BluetoothNode, action: KSPROPERTY_BTAUDIO) -> windows::core::Result<usize> {
    let mut filters: Vec<(IMMDeviceEnumerator, String)> = Vec::new();
    each_render_endpoint(|devices, device, node| {
        if !belongs_to(&node, target) {
            return;
        }
        if let Ok(id) = filter_id(&device) {
            if !filters.iter().any(|(_, f)| *f == id) {
                filters.push((devices.clone(), id));
            }
        }
    })?;
    let property = KSIDENTIFIER {
        Anonymous: KSIDENTIFIER_0 {
            Anonymous: KSIDENTIFIER_0_0 {
                Set: KSPROPSETID_BtAudio,
                Id: action.0 as u32,
                Flags: KSPROPERTY_TYPE_GET,
            },
        },
    };
    let mut accepted = 0;
    for (devices, id) in filters {
        let id = HSTRING::from(id);
        let sent = unsafe {
            devices
                .GetDevice(PCWSTR(id.as_ptr()))
                .and_then(|filter| filter.Activate::<IKsControl>(CLSCTX_ALL, None))
                .and_then(|control| {
                    control.KsProperty(
                        &property,
                        size_of::<KSIDENTIFIER>() as u32,
                        std::ptr::null_mut(),
                        0,
                        &mut 0,
                    )
                })
        };
        accepted += usize::from(sent.is_ok());
    }
    Ok(accepted)
}

fn has_active_audio(target: &BluetoothNode) -> bool {
    endpoints().is_ok_and(|list| list.iter().any(|e| e.active && belongs_to(e, target)))
}

fn wait_for_audio(target: &BluetoothNode, timeout: Duration, nudge: bool) -> bool {
    let started = Instant::now();
    let mut last_nudge = Instant::now();
    while started.elapsed() < timeout {
        if has_active_audio(target) {
            return true;
        }
        if nudge && last_nudge.elapsed() > Duration::from_secs(4) {
            let _ = request_audio(target, KSPROPERTY_ONESHOT_RECONNECT);
            last_nudge = Instant::now();
        }
        thread::sleep(Duration::from_millis(400));
    }
    false
}

fn find_entry(address: &str) -> Result<Option<DeviceEntry>, String> {
    Ok(merge_devices(paired_nodes(), endpoints()?, classify_device)
        .into_iter()
        .find(|d| d.id == address))
}

const NOT_PAIRED: &str = "That device is not paired any more. Add it again.";

pub fn connect(address: &str) -> Result<(), String> {
    init_com();
    if radio_state() == RadioState::Off {
        return Err("Bluetooth is turned off".into());
    }
    let target = paired_node(address).ok_or(NOT_PAIRED)?;
    if has_active_audio(&target) {
        return Ok(());
    }
    let name = &target.name;
    if request_audio(&target, KSPROPERTY_ONESHOT_RECONNECT).map_err(describe)? == 0 {
        return Err(format!("Windows has no audio driver ready for {name}. Remove it here and add it again."));
    }
    if wait_for_audio(&target, CONNECT_TIMEOUT, false) {
        return Ok(());
    }
    Err(format!("{name} did not answer. Switch it on (or take it out of its case) and disconnect it from other phones."))
}

pub fn disconnect(address: &str) -> Result<(), String> {
    init_com();
    let target = paired_node(address).ok_or(NOT_PAIRED)?;
    request_audio(&target, KSPROPERTY_ONESHOT_DISCONNECT).map_err(describe)?;
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(6) {
        if !has_active_audio(&target) {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(250));
    }
    Err(format!("{} is still connected", target.name))
}

/// Forget a paired device, including its LE half.
pub fn remove(address: &str) -> Result<(), String> {
    init_com();
    let mut infos = Vec::new();
    for le in [false, true] {
        for info in paired_information(le).map_err(describe)? {
            if let Some(node) = to_node(&info, le) {
                infos.push((info, node));
            }
        }
    }
    let target = infos
        .iter()
        .find(|(_, n)| n.address == address)
        .map(|(_, n)| n.container.clone())
        .ok_or(NOT_PAIRED)?;
    for (info, node) in &infos {
        let same = node.address == address || (target.is_some() && node.container == target);
        if !same {
            continue;
        }
        let status = info
            .Pairing()
            .and_then(|p| p.UnpairAsync())
            .and_then(|op| op.join())
            .and_then(|r| r.Status())
            .map_err(describe)?;
        if !matches!(
            status,
            DeviceUnpairingResultStatus::Unpaired | DeviceUnpairingResultStatus::AlreadyUnpaired
        ) {
            return Err(format!("Windows could not remove {}", info.Name().unwrap_or_default()));
        }
    }
    Ok(())
}
