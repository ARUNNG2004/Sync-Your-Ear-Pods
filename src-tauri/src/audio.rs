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

/// Decides how much queued sound to skip, so an output keeps in step with the others.
///
/// A queue that never empties is a lasting delay: sound that came in while the device was still
/// opening, or the slow drift between two clocks.
struct BacklogTrimmer {
    rate: u32,
    lowest: usize,
    since: Instant,
}

impl BacklogTrimmer {
    fn new(rate: u32) -> Self {
        Self { rate, lowest: usize::MAX, since: Instant::now() }
    }

    /// Samples (whole stereo frames) to skip when `queued` samples are waiting.
    fn excess(&mut self, queued: usize, now: Instant) -> usize {
        let ms = |n: usize| self.rate as usize * 2 * n / 1000;
        if queued > ms(250) {
            (self.lowest, self.since) = (usize::MAX, now);
            return (queued - ms(20)) & !1;
        }
        self.lowest = self.lowest.min(queued);
        if now.duration_since(self.since) < Duration::from_secs(1) {
            return 0;
        }
        let standing = self.lowest;
        (self.lowest, self.since) = (usize::MAX, now);
        if standing > ms(30) {
            (standing - ms(10)) & !1
        } else {
            0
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
    // "MacBook Pro Speakers", "iMac Speakers", "Mac mini Speakers"
    if low.contains("mac") && low.ends_with("speakers") {
        return "int";
    }
    if low.starts_with("speakers") && int_keywords.iter().any(|k| low.contains(k)) {
        return "int";
    }

    if low.contains("headphones")
        || low.contains("headset")
        || low.contains("earphone")
        || low.contains("usb")
        || low.contains("hdmi")
        // Screens: "LG TV (NVIDIA High Definition Audio)", "DELL (Intel(R) Display Audio)"
        || low.contains("nvidia")
        || low.contains("amd high definition")
        || low.contains("display audio")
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
                let now = Some((ids, inv.default_source_id.clone()));
                if last.is_some() && last != now {
                    let _ = app.emit("devices-changed", inv);
                }
                last = now;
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
        get_default_device, initialize_mta, AudioClient, AudioRenderClient, Device,
        DeviceCollection, Direction, SampleType, ShareMode, WaveFormat,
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

    fn run_capture_loop(
        app: AppHandle,
        running: Arc<AtomicBool>,
        meter_map: Arc<Mutex<Vec<OutputMeterSample>>>,
        source_id: String,
        mut producers: Vec<(String, ringbuf::HeapProd<f32>, Arc<AtomicU32>)>,
    ) {
        let _ = initialize_mta();
        let Ok(dev) = find_render_device_by_id(&source_id) else {
            running.store(false, Ordering::SeqCst);
            let _ = app.emit("routing-stopped", "Source device not found");
            return;
        };

        let Ok(mut audio_client) = dev.get_iaudioclient() else {
            running.store(false, Ordering::SeqCst);
            let _ = app.emit("routing-stopped", "Failed to open source client");
            return;
        };

        let desired_format = WaveFormat::new(32, 32, &SampleType::Float, 48000, 2, None);
        if audio_client
            .initialize_client(
                &desired_format,
                200_000,
                &Direction::Capture,
                &ShareMode::Shared,
                true,
            )
            .is_err()
        {
            running.store(false, Ordering::SeqCst);
            let _ = app.emit("routing-stopped", "Failed to initialize loopback stream");
            return;
        }
        let h_event = audio_client.set_get_eventhandle().ok();

        let Ok(capture_client) = audio_client.get_audiocaptureclient() else {
            running.store(false, Ordering::SeqCst);
            let _ = app.emit("routing-stopped", "Failed to acquire capture client");
            return;
        };

        if audio_client.start_stream().is_err() {
            running.store(false, Ordering::SeqCst);
            let _ = app.emit("routing-stopped", "Failed to start loopback stream");
            return;
        }

        let mut sample_queue = VecDeque::<u8>::with_capacity(48000 * 8);
        let mut last_meter = Instant::now();

        while running.load(Ordering::SeqCst) {
            if capture_client.read_from_device_to_deque(&mut sample_queue).is_err() {
                if running.swap(false, Ordering::SeqCst) {
                    let _ = app.emit("routing-stopped", "The source device stopped");
                }
                break;
            }
            if sample_queue.len() >= 8 {
                let bytes: Vec<u8> = sample_queue.drain(..).collect();
                let mut floats = Vec::with_capacity(bytes.len() / 4);
                for chunk in bytes.chunks_exact(4) {
                    floats.push(f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
                }

                for (_, prod, overruns) in &mut producers {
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
            } else if let Some(ref ev) = h_event {
                let _ = ev.wait_for_event(50);
            } else {
                thread::sleep(Duration::from_millis(5));
            }
        }

        let _ = audio_client.stop_stream();
    }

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
        let Ok(dev) = find_render_device_by_id(&row.device_id) else {
            emit_status(&app, &row.uid, "offline", "Offline");
            return;
        };

        let Ok(mut audio_client) = dev.get_iaudioclient() else {
            emit_status(&app, &row.uid, "error", "Open failed");
            return;
        };

        // Query device mix format first, then fall back cleanly
        let mix_rate = audio_client
            .get_mixformat()
            .map(|f| f.get_samplespersec())
            .unwrap_or(48000);
        let candidate_rates = [mix_rate, 48000, 44100];
        let mut chosen_rate = 48000;
        let mut initialized = false;

        for &rate in &candidate_rates {
            let fmt = WaveFormat::new(32, 32, &SampleType::Float, rate as usize, 2, None);
            if audio_client
                .initialize_client(&fmt, buffer_hns, &Direction::Render, &ShareMode::Shared, false)
                .is_ok()
            {
                chosen_rate = rate;
                initialized = true;
                break;
            }
        }
        if !initialized {
            let fmt = WaveFormat::new(32, 32, &SampleType::Float, 48000, 2, None);
            if audio_client
                .initialize_client(&fmt, buffer_hns, &Direction::Render, &ShareMode::Shared, true)
                .is_ok()
            {
                chosen_rate = 48000;
                initialized = true;
            }
        }
        if !initialized {
            emit_status(&app, &row.uid, "error", "Format unsupported");
            return;
        }
        let _ = audio_client.set_get_eventhandle();

        let Ok(render_client) = audio_client.get_audiorenderclient() else {
            emit_status(&app, &row.uid, "error", "Render failed");
            return;
        };

        let buffer_frames = audio_client.get_bufferframecount().unwrap_or(2048);
        if audio_client.start_stream().is_err() {
            emit_status(&app, &row.uid, "error", "Start failed");
            return;
        }

        // Opening a Bluetooth device takes a moment. Routing may have been stopped meanwhile.
        if !running.load(Ordering::SeqCst) {
            return;
        }
        emit_status(&app, &row.uid, "live", "Playing");
        let mut last_state = ("live".to_string(), "Playing".to_string());
        let mut delay_line = DelayLine::new(chosen_rate, 550);
        let mut eq = ToneEq::new(chosen_rate);
        let mut resampler = StereoResampler::new(48000, chosen_rate);
        let mut underruns: u32 = 0;
        let mut trimmer = BacklogTrimmer::new(48000);
        // Whether the device had sound to play the last time we looked.
        let mut fed = false;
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
                emit_status(&app, &row.uid, &next_status.0, &next_status.1);
                last_state = next_status;
            }

            // Every device runs on its own clock. Drop the backlog of a slow one before the delay
            // becomes audible.
            let excess = trimmer.excess(cons.occupied_len(), Instant::now());
            if excess > 0 {
                cons.skip(excess);
                overruns.fetch_add(1, Ordering::Relaxed);
            }

            let available_in = cons.occupied_len();
            if available_in < 256 {
                // Our queue is often empty between two blocks. It only matters once the device has
                // played everything it had.
                let ran_dry = audio_client
                    .get_available_space_in_frames()
                    .is_ok_and(|space| space >= buffer_frames);
                if fed && ran_dry {
                    underruns = underruns.saturating_add(1);
                    fed = false;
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
                fed = false;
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

            if write_block(&audio_client, &render_client, &running, &block).is_err() {
                emit_status(&app, &row.uid, "error", "Stream error");
                break;
            }
            fed = true;
        }

        let _ = audio_client.stop_stream();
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
#[path = "audio_unix.rs"]
mod platform;
#[cfg(not(any(target_os = "windows", target_os = "android")))]
pub use platform::lists_real_devices;

pub use platform::{list_devices, start_routing, stop_routing, test_output};

#[cfg(test)]
mod tests {
    use super::{classify_device, BacklogTrimmer};
    use std::time::{Duration, Instant};

    #[test]
    fn skips_only_a_lasting_backlog() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut t = BacklogTrimmer { rate: 48_000, lowest: usize::MAX, since: start };
        // 96 samples are 1 ms. A queue that empties now and then is fine.
        assert_eq!([t.excess(9_600, at(100)), t.excess(0, at(600)), t.excess(9_600, at(1100))], [0; 3]);
        // 100 ms that never drain go down to 10 ms.
        assert_eq!(t.excess(9_600, at(1600)), 0);
        assert_eq!(t.excess(9_800, at(2200)), 9_600 - 960);
        // More than 250 ms is dropped at once.
        assert_eq!(t.excess(48_000, at(2300)), 48_000 - 1_920);
    }

    #[test]
    fn tells_built_in_speakers_from_screens() {
        assert_eq!(classify_device("Speakers (Realtek(R) Audio)"), "int");
        assert_eq!(classify_device("MacBook Pro Speakers"), "int");
        assert_eq!(classify_device("LG TV (NVIDIA High Definition Audio)"), "ext");
        assert_eq!(classify_device("DELL U2720Q (Intel(R) Display Audio)"), "ext");
        assert_eq!(classify_device("BlackHole 2ch"), "virt");
    }
}
