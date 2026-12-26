// On Android the audio engine lives in the Kotlin plugin, so most of these go unused there.
#![cfg_attr(target_os = "android", allow(unused_imports, dead_code))]

use crate::config::{BufferPreset, OutputRowConfig};
use crate::dsp::{apply_channel_mode, soft_clip, ChannelMode, DelayLine, StereoResampler, ToneEq};
use ringbuf::{
    traits::{Consumer, Observer, Producer, Split},
    HeapRb,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::{
    atomic::{AtomicBool, AtomicU32, Ordering},
    Arc, Mutex,
};
use std::thread;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioDeviceInfo {
    pub id: String,
    pub name: String,
    pub kind: String, // "bt" | "ext" | "int" | "virt"
    pub sample_rate: u32,
    pub channels: u16,
    pub is_default: bool,
    pub is_hfp: bool,
    pub is_virtual_loopback: bool,
    /// Other ids of the same physical device, so saved rows that used them still resolve.
    #[serde(default)]
    pub alias_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceInventory {
    pub sources: Vec<AudioDeviceInfo>,
    pub outputs: Vec<AudioDeviceInfo>,
    pub default_source_id: String,
    pub os_platform: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RouterStatusEvent {
    pub row_uid: String,
    pub state: String,
    pub text: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OutputMeterSample {
    pub row_uid: String,
    pub rms: f32,
    pub peak: f32,
    pub underruns: u32,
    pub overruns: u32,
    pub queue_fill_pct: u8,
    pub latency_ms: u32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OutputParams {
    pub enabled: bool,
    pub volume: f32,
    pub muted: bool,
    pub delay_ms: u32,
    pub bass_db: f32,
    pub treble_db: f32,
    pub channel_mode: ChannelMode,
}

pub struct RouterState {
    /// Flag of the current routing session. Each session gets its own, so threads of the last one
    /// cannot mistake a quick restart for "keep going".
    running: Mutex<Arc<AtomicBool>>,
    pub master_volume: Arc<AtomicU32>, // stored as f32::to_bits
    pub master_muted: Arc<AtomicBool>,
    pub buffer_preset: Arc<Mutex<BufferPreset>>,
    pub params: Arc<Mutex<HashMap<String, OutputParams>>>,
    pub log_lines: Arc<Mutex<Vec<String>>>,
}

impl Default for RouterState {
    fn default() -> Self {
        Self {
            running: Mutex::new(Arc::new(AtomicBool::new(false))),
            master_volume: Arc::new(AtomicU32::new(100.0_f32.to_bits())),
            master_muted: Arc::new(AtomicBool::new(false)),
            buffer_preset: Arc::new(Mutex::new(BufferPreset::Balanced)),
            params: Arc::new(Mutex::new(HashMap::new())),
            log_lines: Arc::new(Mutex::new(Vec::new())),
        }
    }
}

impl RouterState {
    /// End the current session, if any, and return the flag of a new one.
    fn begin_session(&self) -> Arc<AtomicBool> {
        self.end_session();
        let session = Arc::new(AtomicBool::new(true));
        *self.running.lock().unwrap_or_else(|e| e.into_inner()) = session.clone();
        session
    }

    fn end_session(&self) {
        self.running.lock().unwrap_or_else(|e| e.into_inner()).store(false, Ordering::SeqCst);
    }

    pub fn log(&self, msg: &str) {
        if let Ok(mut logs) = self.log_lines.lock() {
            if logs.len() > 300 {
                logs.drain(..100);
            }
            logs.push(msg.to_string());
        }
    }
}

pub fn classify_device(name: &str) -> &'static str {
    let low = name.to_lowercase();
    let virt_keywords = [
        "ai noise",
        "asus utility",
        "virtual",
        "vb-cable",
        "voicemeeter",
        "steam streaming",
        "nvidia broadcast",
        "sonar",
        "oculus",
        "nahimic",
        "blackhole",
        "soundflower",
        "loopback",
    ];
    if virt_keywords.iter().any(|k| low.contains(k)) {
        return "virt";
    }

    let bt_keywords = [
        "bluetooth",
        "airdopes",
        "rockerz",
        "airpods",
        "buds",
        "tws",
        "wireless",
        "bose",
        "jbl",
        "boat",
        "beats",
        "soundcore",
        "wh-",
        "wf-",
        "hands-free",
    ];
    if bt_keywords.iter().any(|k| low.contains(k)) {
        return "bt";
    }

    let int_keywords = [
        "realtek",
        "intel(r)",
        "conexant",
        "senary",
        "cirrus",
        "high definition audio",
        "built-in",
        "internal",
    ];
    if low.starts_with("speakers") && int_keywords.iter().any(|k| low.contains(k)) {
        return "int";
    }

    if low.contains("headphones")
        || low.contains("headset")
        || low.contains("earphone")
        || low.contains("usb")
        || low.contains("hdmi")
    {
        return "ext";
    }

    if int_keywords.iter().any(|k| low.contains(k)) {
        return "int";
    }

    "ext"
}

/// Android reports device changes by itself, see `mobile.rs`.
#[cfg(not(target_os = "android"))]
pub fn start_hotplug_watcher(app: AppHandle) {
    thread::spawn(move || {
        let mut last: Option<(Vec<String>, String)> = None;
        loop {
            if let Ok(inv) = list_devices() {
                let ids = inv.outputs.iter().map(|d| d.id.clone()).collect();
                let now = (ids, inv.default_source_id.clone());
                if last.as_ref().is_some_and(|last| *last != now) {
                    let _ = app.emit("devices-changed", inv);
                }
                last = Some(now);
            }
            thread::sleep(Duration::from_secs(3));
        }
    });
}

#[cfg(target_os = "windows")]
mod platform {
    use super::*;
    use std::collections::VecDeque;
    use wasapi::{
        get_default_device, initialize_mta, AudioCaptureClient, AudioClient, AudioRenderClient,
        Device, DeviceCollection, Direction, Handle, SampleType, ShareMode, WaveFormat,
    };

    fn find_render_device_by_id(id: &str) -> Result<Device, String> {
        let collection =
            DeviceCollection::new(&Direction::Render).map_err(|e| format!("{e:?}"))?;
        let count = collection.get_nbr_devices().map_err(|e| format!("{e:?}"))?;
        for i in 0..count {
            let dev = collection.get_device_at_index(i).map_err(|e| format!("{e:?}"))?;
            if let Ok(dev_id) = dev.get_id() {
                if dev_id == id {
                    return Ok(dev);
                }
            }
        }
        Err("Audio device not found".to_string())
    }

    pub fn list_devices() -> Result<DeviceInventory, String> {
        let _ = initialize_mta();
        let default_id = get_default_device(&Direction::Render)
            .and_then(|d| d.get_id())
            .unwrap_or_default();

        let collection =
            DeviceCollection::new(&Direction::Render).map_err(|e| format!("{e:?}"))?;
        let count = collection.get_nbr_devices().map_err(|e| format!("{e:?}"))?;

        let endpoints = crate::bluetooth::endpoints().unwrap_or_default();
        let mut sources = Vec::new();
        let mut outputs = Vec::new();

        for i in 0..count {
            let Ok(dev) = collection.get_device_at_index(i) else {
                continue;
            };
            let Ok(id) = dev.get_id() else {
                continue;
            };
            let Ok(name) = dev.get_friendlyname() else {
                continue;
            };
            let (sample_rate, channels) = dev
                .get_iaudioclient()
                .and_then(|c| c.get_mixformat())
                .map(|fmt| (fmt.get_samplespersec(), fmt.get_nchannels()))
                .unwrap_or((48000, 2));

            let is_default = id == default_id;
            let endpoint = endpoints.iter().find(|e| e.id == id);
            // One headset can offer a stereo and a hands-free output. Offer only the stereo one.
            let same_headset = |e: &&crate::devices::EndpointNode| {
                e.active && e.id != id && e.container == endpoint.and_then(|me| me.container.clone())
            };
            let is_bluetooth = endpoint.is_some_and(|e| e.bluetooth);
            let hands_free = endpoint.is_some_and(|e| e.hands_free);
            if hands_free && endpoints.iter().filter(same_headset).any(|e| !e.hands_free) {
                continue;
            }
            let alias_ids: Vec<String> = if is_bluetooth {
                endpoints.iter().filter(same_headset).map(|e| e.id.clone()).collect()
            } else {
                Vec::new()
            };
            let kind = if is_bluetooth { "bt" } else { classify_device(&name) }.to_string();
            let is_hfp = hands_free || (channels == 1 && sample_rate <= 16000);

            sources.push(AudioDeviceInfo {
                id: id.clone(),
                name: format!("{name} [Loopback]"),
                kind: kind.clone(),
                sample_rate,
                channels,
                is_default,
                is_hfp,
                is_virtual_loopback: false,
                alias_ids: alias_ids.clone(),
            });
            outputs.push(AudioDeviceInfo {
                id,
                name,
                kind,
                sample_rate,
                channels,
                is_default,
                is_hfp,
                is_virtual_loopback: false,
                alias_ids,
            });
        }

        Ok(DeviceInventory {
            sources,
            outputs,
            default_source_id: default_id,
            os_platform: "windows".to_string(),
        })
    }

    fn emit_status(app: &AppHandle, uid: &str, state: &str, text: &str) {
        let _ = app.emit(
            "row-status",
            RouterStatusEvent {
                row_uid: uid.to_string(),
                state: state.to_string(),
                text: text.to_string(),
            },
        );
    }

    pub fn start_routing(
        app: AppHandle,
        state: &RouterState,
        source_id: String,
        outputs: Vec<OutputRowConfig>,
    ) -> Result<(), String> {
        let running = state.begin_session();
        let buffer_hns = state
            .buffer_preset
            .lock()
            .map(|b| b.duration_hns())
            .unwrap_or(300_000);

        {
            let mut map = state.params.lock().map_err(|_| "Lock poisoned")?;
            map.clear();
            for row in &outputs {
                map.insert(
                    row.uid.clone(),
                    OutputParams {
                        enabled: row.enabled,
                        volume: row.volume,
                        muted: row.muted,
                        delay_ms: row.delay_ms,
                        bass_db: row.bass_db,
                        treble_db: row.treble_db,
                        channel_mode: row.channel_mode,
                    },
                );
            }
        }

        let meter_map: Arc<Mutex<Vec<OutputMeterSample>>> = Arc::new(Mutex::new(Vec::new()));
        let mut producers = Vec::new();

        for row in outputs {
            // Lock-free SPSC ring buffer (96,000 f32 samples = 1 sec stereo @ 48 kHz)
            let rb = HeapRb::<f32>::new(96_000);
            let (prod, cons) = rb.split();
            let overruns = Arc::new(AtomicU32::new(0));
            producers.push((row.uid.clone(), prod, overruns.clone()));

            let app_w = app.clone();
            let running_w = running.clone();
            let params_w = state.params.clone();
            let master_vol = state.master_volume.clone();
            let master_mute = state.master_muted.clone();
            let meters_w = meter_map.clone();

            thread::spawn(move || {
                run_output_worker(
                    app_w,
                    running_w,
                    params_w,
                    master_vol,
                    master_mute,
                    meters_w,
                    overruns,
                    buffer_hns,
                    row,
                    cons,
                );
            });
        }

        let app_c = app.clone();
        let running_c = running.clone();
        let meters_c = meter_map.clone();
        thread::spawn(move || {
            run_capture_loop(app_c, running_c, meters_c, source_id, producers);
        });

        Ok(())
    }

    pub fn stop_routing(state: &RouterState) {
        state.end_session();
    }

    struct Capture {
        audio_client: AudioClient,
        capture_client: AudioCaptureClient,
        event: Option<Handle>,
    }

    fn open_capture(source_id: &str) -> Result<Capture, &'static str> {
        let dev = find_render_device_by_id(source_id).map_err(|_| "Source device not found")?;
        let mut audio_client = dev.get_iaudioclient().map_err(|_| "Failed to open source client")?;
        let format = WaveFormat::new(32, 32, &SampleType::Float, 48000, 2, None);
        audio_client
            .initialize_client(&format, 200_000, &Direction::Capture, &ShareMode::Shared, true)
            .map_err(|_| "Failed to initialize loopback stream")?;
        let event = audio_client.set_get_eventhandle().ok();
        let capture_client = audio_client
            .get_audiocaptureclient()
            .map_err(|_| "Failed to acquire capture client")?;
        audio_client.start_stream().map_err(|_| "Failed to start loopback stream")?;
        Ok(Capture { audio_client, capture_client, event })
    }

    /// Pause between two tries to open a device, in steps so that stopping stays quick.
    fn wait_before_retry(running: &AtomicBool) {
        for _ in 0..10 {
            if !running.load(Ordering::SeqCst) {
                return;
            }
            thread::sleep(Duration::from_millis(100));
        }
    }

    const CAPTURE_TRIES: u32 = 5;

    fn run_capture_loop(
        app: AppHandle,
        running: Arc<AtomicBool>,
        meter_map: Arc<Mutex<Vec<OutputMeterSample>>>,
        source_id: String,
        mut producers: Vec<(String, ringbuf::HeapProd<f32>, Arc<AtomicU32>)>,
    ) {
        let _ = initialize_mta();
        let mut failures = 0;
        // Windows closes the stream when a headset connects, drops out or changes mode. Reopen it.
        while running.load(Ordering::SeqCst) {
            match open_capture(&source_id) {
                Ok(capture) => {
                    failures = 0;
                    capture_until_error(&app, &running, &meter_map, &capture, &mut producers);
                    let _ = capture.audio_client.stop_stream();
                }
                Err(reason) => {
                    failures += 1;
                    if failures >= CAPTURE_TRIES {
                        if running.swap(false, Ordering::SeqCst) {
                            let _ = app.emit("routing-stopped", reason);
                        }
                        return;
                    }
                }
            }
            wait_before_retry(&running);
        }
    }

    fn capture_until_error(
        app: &AppHandle,
        running: &AtomicBool,
        meter_map: &Mutex<Vec<OutputMeterSample>>,
        capture: &Capture,
        producers: &mut [(String, ringbuf::HeapProd<f32>, Arc<AtomicU32>)],
    ) {
        let mut sample_queue = VecDeque::<u8>::with_capacity(48000 * 8);
        let mut last_meter = Instant::now();

        while running.load(Ordering::SeqCst) {
            if capture.capture_client.read_from_device_to_deque(&mut sample_queue).is_err() {
                return;
            }
            if sample_queue.len() >= 8 {
                let bytes: Vec<u8> = sample_queue.drain(..).collect();
                let mut floats = Vec::with_capacity(bytes.len() / 4);
                for chunk in bytes.chunks_exact(4) {
                    floats.push(f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
                }

                for (_, prod, overruns) in producers.iter_mut() {
                    let pushed = prod.push_slice(&floats);
                    if pushed < floats.len() {
                        overruns.fetch_add(1, Ordering::Relaxed);
                    }
                }

                if last_meter.elapsed() >= Duration::from_millis(33) && !floats.is_empty() {
                    let sum_sq: f32 = floats.iter().map(|s| s * s).sum();
                    let rms = (sum_sq / floats.len() as f32).sqrt();
                    let _ = app.emit("audio-level", (rms * 3.5).min(1.0));
                    if let Ok(mut list) = meter_map.lock() {
                        if !list.is_empty() {
                            let _ = app.emit("output-meters", list.clone());
                            list.clear();
                        }
                    }
                    last_meter = Instant::now();
                }
            } else if let Some(ev) = &capture.event {
                let _ = ev.wait_for_event(50);
            } else {
                thread::sleep(Duration::from_millis(5));
            }
        }
    }

    /// 250 ms and 60 ms of stereo audio at 48 kHz.
    const MAX_BACKLOG: usize = 24_000;
    const TARGET_BACKLOG: usize = 5_760;

    /// Write a block in pieces that fit: WASAPI rejects a write larger than the free space.
    fn write_block(
        audio_client: &AudioClient,
        render_client: &AudioRenderClient,
        running: &AtomicBool,
        block: &[f32],
    ) -> Result<(), wasapi::WasapiError> {
        let mut rest = block;
        while rest.len() >= 2 && running.load(Ordering::SeqCst) {
            let space = audio_client.get_available_space_in_frames()? as usize * 2;
            if space == 0 {
                thread::sleep(Duration::from_millis(2));
                continue;
            }
            let (now, later) = rest.split_at(space.min(rest.len()));
            let bytes: Vec<u8> = now.iter().flat_map(|s| s.to_le_bytes()).collect();
            render_client.write_to_device(now.len() / 2, &bytes, None)?;
            rest = later;
        }
        Ok(())
    }

    struct Output {
        audio_client: AudioClient,
        render_client: AudioRenderClient,
        rate: u32,
        buffer_frames: u32,
    }

    /// Open a device for playback. The error is the row's state and text.
    fn open_output(
        device_id: &str,
        buffer_hns: i64,
    ) -> Result<Output, (&'static str, &'static str)> {
        let dev = find_render_device_by_id(device_id).map_err(|_| ("offline", "Offline"))?;
        let open = || dev.get_iaudioclient().map_err(|_| ("error", "Open failed"));

        let mix_rate = open()?.get_mixformat().map(|f| f.get_samplespersec()).unwrap_or(48000);
        // The device's own rate first, then common ones, then let Windows convert.
        let attempts = [(mix_rate, false), (48000, false), (44100, false), (48000, true)];
        for (rate, convert) in attempts {
            // A client that failed to initialize cannot be used again.
            let mut audio_client = open()?;
            let format = WaveFormat::new(32, 32, &SampleType::Float, rate as usize, 2, None);
            if audio_client
                .initialize_client(&format, buffer_hns, &Direction::Render, &ShareMode::Shared, convert)
                .is_err()
            {
                continue;
            }
            let _ = audio_client.set_get_eventhandle();
            let render_client =
                audio_client.get_audiorenderclient().map_err(|_| ("error", "Render failed"))?;
            let buffer_frames = audio_client.get_bufferframecount().unwrap_or(2048);
            audio_client.start_stream().map_err(|_| ("error", "Start failed"))?;
            return Ok(Output { audio_client, render_client, rate, buffer_frames });
        }
        Err(("error", "Format unsupported"))
    }

    #[allow(clippy::too_many_arguments)]
    fn run_output_worker(
        app: AppHandle,
        running: Arc<AtomicBool>,
        params_map: Arc<Mutex<HashMap<String, OutputParams>>>,
        master_vol: Arc<AtomicU32>,
        master_mute: Arc<AtomicBool>,
        meter_map: Arc<Mutex<Vec<OutputMeterSample>>>,
        overruns: Arc<AtomicU32>,
        buffer_hns: i64,
        row: OutputRowConfig,
        mut cons: ringbuf::HeapCons<f32>,
    ) {
        let _ = initialize_mta();
        let mut last_error = None;
        // A Bluetooth headset often refuses the first tries right after it connects, and can drop
        // out later. Keep trying until routing stops.
        while running.load(Ordering::SeqCst) {
            let error = match open_output(&row.device_id, buffer_hns) {
                Ok(output) => {
                    last_error = None;
                    let played = play_until_error(
                        &app, &running, &params_map, &master_vol, &master_mute, &meter_map,
                        &overruns, &row, &mut cons, &output,
                    );
                    let _ = output.audio_client.stop_stream();
                    if played.is_ok() {
                        return;
                    }
                    ("error", "Reconnecting...")
                }
                Err(error) => error,
            };
            if last_error != Some(error) && running.load(Ordering::SeqCst) {
                emit_status(&app, &row.uid, error.0, error.1);
                last_error = Some(error);
            }
            wait_before_retry(&running);
        }
    }

    /// Play the queue until routing stops (`Ok`) or the device fails (`Err`).
    #[allow(clippy::too_many_arguments)]
    fn play_until_error(
        app: &AppHandle,
        running: &AtomicBool,
        params_map: &Mutex<HashMap<String, OutputParams>>,
        master_vol: &AtomicU32,
        master_mute: &AtomicBool,
        meter_map: &Mutex<Vec<OutputMeterSample>>,
        overruns: &AtomicU32,
        row: &OutputRowConfig,
        cons: &mut ringbuf::HeapCons<f32>,
        output: &Output,
    ) -> Result<(), wasapi::WasapiError> {
        let Output { audio_client, render_client, rate, buffer_frames } = output;
        let (chosen_rate, buffer_frames) = (*rate, *buffer_frames);

        emit_status(app, &row.uid, "live", "Playing");
        let mut last_state = ("live".to_string(), "Playing".to_string());
        let mut delay_line = DelayLine::new(chosen_rate, 550);
        let mut eq = ToneEq::new(chosen_rate);
        let mut resampler = StereoResampler::new(48000, chosen_rate);
        let mut underruns: u32 = 0;
        let mut peak_hold: f32 = 0.0;
        let mut last_meter = Instant::now();
        let mut scratch = vec![0.0_f32; 4096];

        while running.load(Ordering::SeqCst) {
            let cur_params = params_map
                .lock()
                .ok()
                .and_then(|m| m.get(&row.uid).cloned())
                .unwrap_or(OutputParams {
                    enabled: row.enabled,
                    volume: row.volume,
                    muted: row.muted,
                    delay_ms: row.delay_ms,
                    bass_db: row.bass_db,
                    treble_db: row.treble_db,
                    channel_mode: row.channel_mode,
                });

            let m_muted = master_mute.load(Ordering::Relaxed);
            let m_vol = f32::from_bits(master_vol.load(Ordering::Relaxed));

            let next_status = if !cur_params.enabled {
                ("idle".to_string(), "Disabled".to_string())
            } else if cur_params.muted || m_muted {
                ("muted".to_string(), "Muted".to_string())
            } else {
                ("live".to_string(), "Playing".to_string())
            };
            if next_status != last_state {
                emit_status(app, &row.uid, &next_status.0, &next_status.1);
                last_state = next_status;
            }

            // Every device runs on its own clock. Drop the backlog of a slow one before the delay
            // becomes audible.
            let backlog = cons.occupied_len();
            if backlog > MAX_BACKLOG {
                cons.skip((backlog - TARGET_BACKLOG) & !1);
                overruns.fetch_add(1, Ordering::Relaxed);
            }

            let available_in = cons.occupied_len();
            if available_in < 256 {
                if cur_params.enabled && !cur_params.muted && !m_muted {
                    underruns = underruns.saturating_add(1);
                }
                thread::sleep(Duration::from_millis(4));
                continue;
            }

            let to_pop = available_in.min(scratch.len());
            let to_pop = to_pop - (to_pop % 2);
            let popped = cons.pop_slice(&mut scratch[..to_pop]);
            if popped < 2 {
                continue;
            }

            if !cur_params.enabled || cur_params.muted || m_muted {
                continue;
            }

            let mut block = resampler.process_interleaved(&scratch[..popped]);
            if block.is_empty() {
                continue;
            }

            delay_line.set_delay_ms(cur_params.delay_ms);
            delay_line.process_stereo_in_place(&mut block);

            eq.set_gains(cur_params.bass_db, cur_params.treble_db);
            eq.process_stereo_in_place(&mut block);

            let gain = (cur_params.volume / 100.0) * (m_vol / 100.0);
            let mut sum_sq = 0.0_f32;
            let mut max_abs = 0.0_f32;
            for frame in block.chunks_exact_mut(2) {
                let (cl, cr) = apply_channel_mode(frame[0], frame[1], cur_params.channel_mode);
                let l = soft_clip(cl * gain);
                let r = soft_clip(cr * gain);
                frame[0] = l;
                frame[1] = r;
                sum_sq += l * l + r * r;
                max_abs = max_abs.max(l.abs()).max(r.abs());
            }

            if last_meter.elapsed() >= Duration::from_millis(33) {
                let rms = (sum_sq / block.len().max(1) as f32).sqrt();
                peak_hold = (peak_hold * 0.92).max(max_abs);
                let q_pct = ((cons.occupied_len() as f32 / 96_000.0) * 100.0).min(100.0) as u8;
                let base_lat = ((buffer_frames as f32 / chosen_rate as f32) * 1000.0) as u32;
                if let Ok(mut list) = meter_map.lock() {
                    list.push(OutputMeterSample {
                        row_uid: row.uid.clone(),
                        rms: (rms * 3.5).min(1.0),
                        peak: peak_hold.min(1.0),
                        underruns,
                        overruns: overruns.load(Ordering::Relaxed),
                        queue_fill_pct: q_pct,
                        latency_ms: base_lat + cur_params.delay_ms,
                    });
                }
                last_meter = Instant::now();
            }

            write_block(audio_client, render_client, running, &block)?;
        }
        Ok(())
    }

    pub fn test_output(device_id: String) -> Result<(), String> {
        let _ = initialize_mta();
        let dev = find_render_device_by_id(&device_id)?;
        let mut audio_client = dev.get_iaudioclient().map_err(|e| format!("{e:?}"))?;
        let format = WaveFormat::new(32, 32, &SampleType::Float, 48000, 2, None);
        audio_client
            .initialize_client(&format, 400_000, &Direction::Render, &ShareMode::Shared, true)
            .map_err(|e| format!("{e:?}"))?;
        let _ = audio_client.set_get_eventhandle();
        let render_client = audio_client
            .get_audiorenderclient()
            .map_err(|e| format!("{e:?}"))?;
        let buf_frames = audio_client.get_bufferframecount().unwrap_or(2048);
        audio_client.start_stream().map_err(|e| format!("{e:?}"))?;

        let notes = [(523.25_f32, 0.14_f32), (659.25_f32, 0.20_f32)];
        let mut samples = Vec::new();
        for (freq, dur) in notes {
            let n = (48000.0 * dur) as usize;
            for i in 0..n {
                let t = i as f32 / 48000.0;
                let env = (t / 0.015).min(1.0) * ((dur - t) / 0.04).min(1.0);
                let s = 0.20 * (2.0 * std::f32::consts::PI * freq * t).sin() * env;
                samples.push(s);
                samples.push(s);
            }
        }

        let mut idx = 0;
        while idx < samples.len() {
            let pad = audio_client.get_current_padding().unwrap_or(0);
            let avail = buf_frames.saturating_sub(pad) as usize * 2;
            if avail < 2 {
                thread::sleep(Duration::from_millis(5));
                continue;
            }
            let take = avail.min(samples.len() - idx);
            let take = take - (take % 2);
            let mut bytes = Vec::with_capacity(take * 4);
            for &s in &samples[idx..idx + take] {
                bytes.extend_from_slice(&s.to_le_bytes());
            }
            let _ = render_client.write_to_device(take / 2, &bytes, None);
            idx += take;
        }
        thread::sleep(Duration::from_millis(120));
        let _ = audio_client.stop_stream();
        Ok(())
    }
}

#[cfg(target_os = "android")]
use crate::mobile as platform;

#[cfg(not(any(target_os = "windows", target_os = "android")))]
mod platform {
    use super::*;
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    use std::sync::mpsc;

    pub fn list_devices() -> Result<DeviceInventory, String> {
        let host = cpal::default_host();
        let default_in_name = host
            .default_input_device()
            .and_then(|d| d.name().ok())
            .unwrap_or_default();
        let default_out_name = host
            .default_output_device()
            .and_then(|d| d.name().ok())
            .unwrap_or_default();

        let mut sources = Vec::new();
        let mut default_source_id = String::new();
        if let Ok(inputs) = host.input_devices() {
            for dev in inputs {
                let Ok(name) = dev.name() else { continue };
                let cfg = dev.default_input_config().ok();
                let sample_rate = cfg.as_ref().map(|c| c.sample_rate().0).unwrap_or(48000);
                let channels = cfg.as_ref().map(|c| c.channels()).unwrap_or(2);
                let low = name.to_lowercase();
                let is_virtual_loopback = low.contains("blackhole")
                    || low.contains("loopback")
                    || low.contains("soundflower")
                    || low.contains("monitor");
                let display_name = if is_virtual_loopback && cfg!(target_os = "macos") {
                    format!("{name} (System Audio)")
                } else {
                    name.clone()
                };
                let is_default = if cfg!(target_os = "linux") && low.contains("monitor") {
                    true
                } else {
                    name == default_in_name
                };
                if is_default && default_source_id.is_empty() {
                    default_source_id = name.clone();
                }
                sources.push(AudioDeviceInfo {
                    id: name.clone(),
                    name: display_name,
                    kind: classify_device(&name).to_string(),
                    sample_rate,
                    channels,
                    is_default,
                    is_hfp: channels == 1 && sample_rate <= 16000,
                    is_virtual_loopback,
                    alias_ids: Vec::new(),
                });
            }
        }

        let mut outputs = Vec::new();
        if let Ok(outs) = host.output_devices() {
            for dev in outs {
                let Ok(name) = dev.name() else { continue };
                let cfg = dev.default_output_config().ok();
                let sample_rate = cfg.as_ref().map(|c| c.sample_rate().0).unwrap_or(48000);
                let channels = cfg.as_ref().map(|c| c.channels()).unwrap_or(2);
                outputs.push(AudioDeviceInfo {
                    id: name.clone(),
                    name: name.clone(),
                    kind: classify_device(&name).to_string(),
                    sample_rate,
                    channels,
                    is_default: name == default_out_name,
                    is_hfp: channels == 1 && sample_rate <= 16000,
                    is_virtual_loopback: false,
                    alias_ids: Vec::new(),
                });
            }
        }

        if default_source_id.is_empty() {
            if let Some(first) = sources.first() {
                default_source_id = first.id.clone();
            }
        }

        let os_platform = if cfg!(target_os = "macos") {
            "macos"
        } else {
            "linux"
        };

        Ok(DeviceInventory {
            sources,
            outputs,
            default_source_id,
            os_platform: os_platform.to_string(),
        })
    }

    fn emit_status(app: &AppHandle, uid: &str, state: &str, text: &str) {
        let _ = app.emit(
            "row-status",
            RouterStatusEvent {
                row_uid: uid.to_string(),
                state: state.to_string(),
                text: text.to_string(),
            },
        );
    }

    pub fn start_routing(
        app: AppHandle,
        state: &RouterState,
        source_id: String,
        outputs: Vec<OutputRowConfig>,
    ) -> Result<(), String> {
        let running = state.begin_session();
        {
            let mut map = state.params.lock().map_err(|_| "Lock poisoned")?;
            map.clear();
            for row in &outputs {
                map.insert(
                    row.uid.clone(),
                    OutputParams {
                        enabled: row.enabled,
                        volume: row.volume,
                        muted: row.muted,
                        delay_ms: row.delay_ms,
                        bass_db: row.bass_db,
                        treble_db: row.treble_db,
                        channel_mode: row.channel_mode,
                    },
                );
            }
        }

        let host = cpal::default_host();
        let src_rate = host
            .input_devices()
            .ok()
            .and_then(|mut ds| ds.find(|d| d.name().ok().as_deref() == Some(&source_id)))
            .and_then(|d| d.default_input_config().ok())
            .map(|c| c.sample_rate().0)
            .unwrap_or(48000);

        let mut producers = Vec::new();
        for row in outputs {
            let rb = HeapRb::<f32>::new(96_000);
            let (prod, cons) = rb.split();
            producers.push(prod);
            let app_w = app.clone();
            let running_w = running.clone();
            let params_w = state.params.clone();
            let master_vol = state.master_volume.clone();
            let master_mute = state.master_muted.clone();
            thread::spawn(move || {
                run_cpal_output(
                    app_w,
                    running_w,
                    params_w,
                    master_vol,
                    master_mute,
                    src_rate,
                    row,
                    cons,
                );
            });
        }

        let app_c = app.clone();
        let running_c = running.clone();
        thread::spawn(move || run_cpal_capture(app_c, running_c, source_id, producers));
        Ok(())
    }

    pub fn stop_routing(state: &RouterState) {
        state.end_session();
    }

    fn run_cpal_capture(
        app: AppHandle,
        running: Arc<AtomicBool>,
        source_id: String,
        mut producers: Vec<ringbuf::HeapProd<f32>>,
    ) {
        let host = cpal::default_host();
        let Ok(mut inputs) = host.input_devices() else {
            running.store(false, Ordering::SeqCst);
            let _ = app.emit("routing-stopped", "No input devices found");
            return;
        };
        let Some(dev) = inputs.find(|d| d.name().ok().as_deref() == Some(&source_id)) else {
            running.store(false, Ordering::SeqCst);
            let _ = app.emit("routing-stopped", "Source device not found");
            return;
        };

        let Ok(cfg) = dev.default_input_config() else {
            running.store(false, Ordering::SeqCst);
            let _ = app.emit("routing-stopped", "Failed to read source config");
            return;
        };
        let channels = cfg.channels() as usize;
        let last_meter = Arc::new(Mutex::new(Instant::now()));
        let app_cb = app.clone();
        let meter_cb = last_meter.clone();

        let stream = dev.build_input_stream(
            &cfg.into(),
            move |data: &[f32], _: &cpal::InputCallbackInfo| {
                let mut stereo = Vec::with_capacity((data.len() / channels.max(1)) * 2);
                if channels == 1 {
                    for &s in data {
                        stereo.push(s);
                        stereo.push(s);
                    }
                } else {
                    for frame in data.chunks_exact(channels) {
                        stereo.push(frame[0]);
                        stereo.push(frame[1]);
                    }
                }

                if let Ok(mut t) = meter_cb.lock() {
                    if t.elapsed() >= Duration::from_millis(33) && !stereo.is_empty() {
                        let rms = (stereo.iter().map(|s| s * s).sum::<f32>()
                            / stereo.len() as f32)
                            .sqrt();
                        let _ = app_cb.emit("audio-level", (rms * 3.5).min(1.0));
                        *t = Instant::now();
                    }
                }

                for prod in &mut producers {
                    let _ = prod.push_slice(&stereo);
                }
            },
            |_| {},
            None,
        );

        let Ok(stream) = stream else {
            running.store(false, Ordering::SeqCst);
            let _ = app.emit("routing-stopped", "Failed to open source stream");
            return;
        };
        if stream.play().is_err() {
            running.store(false, Ordering::SeqCst);
            let _ = app.emit("routing-stopped", "Failed to start source stream");
            return;
        }
        while running.load(Ordering::SeqCst) {
            thread::sleep(Duration::from_millis(50));
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn run_cpal_output(
        app: AppHandle,
        running: Arc<AtomicBool>,
        params_map: Arc<Mutex<HashMap<String, OutputParams>>>,
        master_vol: Arc<AtomicU32>,
        master_mute: Arc<AtomicBool>,
        src_rate: u32,
        row: OutputRowConfig,
        mut cons: ringbuf::HeapCons<f32>,
    ) {
        let host = cpal::default_host();
        let Ok(mut outs) = host.output_devices() else {
            emit_status(&app, &row.uid, "offline", "Offline");
            return;
        };
        let Some(dev) = outs.find(|d| d.name().ok().as_deref() == Some(&row.device_id)) else {
            emit_status(&app, &row.uid, "offline", "Offline");
            return;
        };
        let Ok(cfg) = dev.default_output_config() else {
            emit_status(&app, &row.uid, "error", "Init failed");
            return;
        };
        let out_rate = cfg.sample_rate().0;
        let out_ch = cfg.channels() as usize;

        let out_rb = HeapRb::<f32>::new(96_000);
        let (mut out_prod, mut out_cons) = out_rb.split();
        let params_cb = params_map.clone();
        let uid_cb = row.uid.clone();
        let master_v_cb = master_vol.clone();
        let master_m_cb = master_mute.clone();

        let stream = dev.build_output_stream(
            &cfg.into(),
            move |data: &mut [f32], _: &cpal::OutputCallbackInfo| {
                let p = params_cb
                    .lock()
                    .ok()
                    .and_then(|m| m.get(&uid_cb).cloned())
                    .unwrap_or(OutputParams {
                        enabled: true,
                        volume: 100.0,
                        muted: false,
                        delay_ms: 0,
                        bass_db: 0.0,
                        treble_db: 0.0,
                        channel_mode: ChannelMode::Stereo,
                    });
                let m_muted = master_m_cb.load(Ordering::Relaxed);
                let m_vol = f32::from_bits(master_v_cb.load(Ordering::Relaxed));
                if !p.enabled || p.muted || m_muted {
                    data.fill(0.0);
                    return;
                }
                let gain = (p.volume / 100.0) * (m_vol / 100.0);
                let mut tmp = [0.0_f32; 2];
                for frame in data.chunks_mut(out_ch.max(1)) {
                    let got = out_cons.pop_slice(&mut tmp);
                    let (l, r) = if got == 2 {
                        apply_channel_mode(tmp[0], tmp[1], p.channel_mode)
                    } else {
                        (0.0, 0.0)
                    };
                    let l = soft_clip(l * gain);
                    let r = soft_clip(r * gain);
                    if out_ch == 1 {
                        frame[0] = (l + r) * 0.5;
                    } else {
                        frame[0] = l;
                        frame[1] = r;
                        for extra in frame.iter_mut().skip(2) {
                            *extra = 0.0;
                        }
                    }
                }
            },
            |_| {},
            None,
        );

        let Ok(stream) = stream else {
            emit_status(&app, &row.uid, "error", "Open failed");
            return;
        };
        if stream.play().is_err() {
            emit_status(&app, &row.uid, "error", "Start failed");
            return;
        }
        emit_status(&app, &row.uid, "live", "Playing");

        let mut resampler = StereoResampler::new(src_rate, out_rate);
        let mut delay_line = DelayLine::new(out_rate, 550);
        let mut eq = ToneEq::new(out_rate);
        let mut scratch = vec![0.0_f32; 4096];

        while running.load(Ordering::SeqCst) {
            let avail = cons.occupied_len();
            if avail < 256 {
                thread::sleep(Duration::from_millis(4));
                continue;
            }
            let n = avail.min(scratch.len());
            let n = n - (n % 2);
            let popped = cons.pop_slice(&mut scratch[..n]);
            if popped < 2 {
                continue;
            }
            let mut block = resampler.process_interleaved(&scratch[..popped]);
            if block.is_empty() {
                continue;
            }
            if let Ok(m) = params_map.lock() {
                if let Some(p) = m.get(&row.uid) {
                    delay_line.set_delay_ms(p.delay_ms);
                    eq.set_gains(p.bass_db, p.treble_db);
                }
            }
            delay_line.process_stereo_in_place(&mut block);
            eq.process_stereo_in_place(&mut block);
            let _ = out_prod.push_slice(&block);
        }
    }

    pub fn test_output(device_id: String) -> Result<(), String> {
        let host = cpal::default_host();
        let mut outs = host.output_devices().map_err(|e| e.to_string())?;
        let dev = outs
            .find(|d| d.name().ok().as_deref() == Some(&device_id))
            .ok_or_else(|| "Device not found".to_string())?;
        let cfg = dev.default_output_config().map_err(|e| e.to_string())?;
        let rate = cfg.sample_rate().0 as f32;
        let ch = cfg.channels() as usize;
        let mut idx = 0usize;
        let notes = [(523.25_f32, 0.14_f32), (659.25_f32, 0.20_f32)];
        let mut samples = Vec::new();
        for (freq, dur) in notes {
            let n = (rate * dur) as usize;
            for i in 0..n {
                let t = i as f32 / rate;
                let env = (t / 0.015).min(1.0) * ((dur - t) / 0.04).min(1.0);
                samples.push(0.20 * (2.0 * std::f32::consts::PI * freq * t).sin() * env);
            }
        }
        let stream = dev
            .build_output_stream(
                &cfg.into(),
                move |data: &mut [f32], _| {
                    for frame in data.chunks_mut(ch.max(1)) {
                        let s = samples.get(idx).copied().unwrap_or(0.0);
                        idx += 1;
                        for v in frame.iter_mut() {
                            *v = s;
                        }
                    }
                },
                |_| {},
                None,
            )
            .map_err(|e| e.to_string())?;
        stream.play().map_err(|e| e.to_string())?;
        thread::sleep(Duration::from_millis(400));
        Ok(())
    }
}

pub use platform::{list_devices, start_routing, stop_routing, test_output};
