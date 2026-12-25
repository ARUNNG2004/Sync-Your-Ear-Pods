//! macOS and Linux audio engine.
//!
//! macOS goes through CoreAudio (`cpal`). Linux talks to PulseAudio or PipeWire, which know every
//! Bluetooth headset by name, and falls back to ALSA (`cpal`) when neither is running.

use super::*;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::sync::atomic::AtomicUsize;

type Producers = Vec<ringbuf::HeapProd<f32>>;

/// Everything the threads of one routing session share.
#[derive(Clone)]
struct Session {
    app: AppHandle,
    running: Arc<AtomicBool>,
    params: Arc<Mutex<HashMap<String, OutputParams>>>,
    master_volume: Arc<AtomicU32>,
    master_muted: Arc<AtomicBool>,
    meters: Arc<Mutex<HashMap<String, OutputMeterSample>>>,
    buffer_ms: u32,
}

impl Session {
    fn active(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }

    /// End the session because the source failed.
    fn fail(&self, reason: &str) {
        if self.running.swap(false, Ordering::SeqCst) {
            let _ = self.app.emit("routing-stopped", reason);
        }
    }

    fn status(&self, uid: &str, state: &str, text: &str) {
        let _ = self.app.emit(
            "row-status",
            RouterStatusEvent {
                row_uid: uid.to_string(),
                state: state.to_string(),
                text: text.to_string(),
            },
        );
    }
}

/// Copies captured stereo sound to the queue of every output and reports the source level.
struct Fanout {
    app: AppHandle,
    producers: Producers,
    last_meter: Instant,
}

impl Fanout {
    fn push(&mut self, stereo: &[f32]) {
        if self.last_meter.elapsed() >= Duration::from_millis(33) && !stereo.is_empty() {
            let rms = (stereo.iter().map(|s| s * s).sum::<f32>() / stereo.len() as f32).sqrt();
            let _ = self.app.emit("audio-level", (rms * 3.5).min(1.0));
            self.last_meter = Instant::now();
        }
        for prod in &mut self.producers {
            // Whole frames only, or a full queue would swap left and right.
            let n = prod.vacant_len().min(stereo.len()) & !1;
            prod.push_slice(&stereo[..n]);
        }
    }
}

/// An open output device. Its buffer is short, so waiting for room keeps us on the device's clock.
trait Sink {
    fn rate(&self) -> u32;
    fn latency_ms(&self) -> u32;
    fn underruns(&self) -> u32;
    fn alive(&self) -> bool;
    /// Wait for room and write interleaved stereo. False once the device or the session is gone.
    fn write(&mut self, block: &[f32], running: &AtomicBool) -> bool;
}

/// Row state and text to show when an output cannot be opened.
type OpenError = (&'static str, &'static str);

pub fn list_devices() -> Result<DeviceInventory, String> {
    #[cfg(target_os = "linux")]
    if let Some(inventory) = pulse::list_devices() {
        return Ok(inventory);
    }
    Ok(native::list_devices())
}

/// False when the output list is ALSA's, which has dozens of aliases for each sound card.
pub fn lists_real_devices() -> bool {
    #[cfg(target_os = "linux")]
    return pulse::list_devices().is_some();
    #[cfg(not(target_os = "linux"))]
    true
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
            map.insert(row.uid.clone(), params_of(row));
        }
    }
    let preset = state.buffer_preset.lock().map(|p| *p).unwrap_or(BufferPreset::Balanced);
    let session = Session {
        app,
        running,
        params: state.params.clone(),
        master_volume: state.master_volume.clone(),
        master_muted: state.master_muted.clone(),
        meters: Arc::default(),
        buffer_ms: match preset {
            BufferPreset::Low => 15,
            BufferPreset::Balanced => 30,
            BufferPreset::Stable => 60,
        },
    };

    #[cfg(target_os = "linux")]
    let use_pulse = pulse::list_devices().is_some();
    #[cfg(not(target_os = "linux"))]
    let use_pulse = false;
    let source_rate = if use_pulse { RATE } else { native::source_rate(&source_id) };

    let mut producers = Producers::new();
    for row in outputs {
        let (prod, cons) = HeapRb::<f32>::new(96_000).split();
        producers.push(prod);
        let s = session.clone();
        thread::spawn(move || {
            #[cfg(target_os = "linux")]
            if use_pulse {
                let sink = pulse::PulseSink::open(&s, &row.device_id);
                return run_output(&s, &row, source_rate, cons, sink);
            }
            let sink = native::CpalSink::open(&row.device_id, s.buffer_ms);
            run_output(&s, &row, source_rate, cons, sink);
        });
    }

    let s = session.clone();
    thread::spawn(move || {
        while s.active() {
            if let Ok(meters) = s.meters.lock() {
                let _ = s.app.emit("output-meters", meters.values().cloned().collect::<Vec<_>>());
            }
            thread::sleep(Duration::from_millis(40));
        }
    });

    thread::spawn(move || {
        let fanout =
            Fanout { app: session.app.clone(), producers, last_meter: Instant::now() };
        #[cfg(target_os = "linux")]
        if use_pulse {
            return pulse::capture(&session, &source_id, fanout);
        }
        native::capture(&session, &source_id, fanout);
    });
    Ok(())
}

pub fn stop_routing(state: &RouterState) {
    state.end_session();
}

pub fn test_output(device_id: String) -> Result<(), String> {
    let running = AtomicBool::new(true);
    #[cfg(target_os = "linux")]
    if pulse::list_devices().is_some() {
        return pulse::play(&device_id, &test_notes(RATE));
    }
    let mut sink =
        native::CpalSink::open(&device_id, 60).map_err(|(_, text)| text.to_string())?;
    let mut notes = test_notes(sink.rate());
    // The device only starts once its buffer has filled up, and the last note needs time to play.
    notes.resize(notes.len() + sink.rate() as usize / 2, 0.0);
    if sink.write(&notes, &running) {
        Ok(())
    } else {
        Err("The device stopped while playing".into())
    }
}

const RATE: u32 = 48_000;

fn params_of(row: &OutputRowConfig) -> OutputParams {
    OutputParams {
        enabled: row.enabled,
        volume: row.volume,
        muted: row.muted,
        delay_ms: row.delay_ms,
        bass_db: row.bass_db,
        treble_db: row.treble_db,
        channel_mode: row.channel_mode,
    }
}

/// Two short notes, interleaved stereo.
fn test_notes(rate: u32) -> Vec<f32> {
    let mut samples = Vec::new();
    for (freq, dur) in [(523.25_f32, 0.14_f32), (659.25, 0.20)] {
        for i in 0..(rate as f32 * dur) as usize {
            let t = i as f32 / rate as f32;
            let env = (t / 0.015).min(1.0) * ((dur - t) / 0.04).min(1.0);
            let s = 0.20 * (2.0 * std::f32::consts::PI * freq * t).sin() * env;
            samples.extend([s, s]);
        }
    }
    samples
}

fn run_output<S: Sink>(
    session: &Session,
    row: &OutputRowConfig,
    source_rate: u32,
    mut cons: ringbuf::HeapCons<f32>,
    sink: Result<S, OpenError>,
) {
    let mut sink = match sink {
        Ok(sink) => sink,
        Err((state, text)) if session.active() => return session.status(&row.uid, state, text),
        Err(_) => return,
    };
    let rate = sink.rate();
    let mut resampler = StereoResampler::new(source_rate, rate);
    let mut delay_line = DelayLine::new(rate, 550);
    let mut eq = ToneEq::new(rate);
    let mut scratch = vec![0.0_f32; 2048];
    let mut trimmer = BacklogTrimmer::new(source_rate);
    let mut overruns = 0_u32;
    let mut peak = 0.0_f32;
    let mut last_meter = Instant::now();
    let mut last_status = "";

    while session.active() {
        let p = session
            .params
            .lock()
            .ok()
            .and_then(|m| m.get(&row.uid).cloned())
            .unwrap_or_else(|| params_of(row));
        let silent = !p.enabled || p.muted || session.master_muted.load(Ordering::Relaxed);
        let (state, text) = match (p.enabled, silent) {
            (false, _) => ("idle", "Disabled"),
            (true, true) => ("muted", "Muted"),
            (true, false) => ("live", "Playing"),
        };
        if !sink.alive() {
            return session.status(&row.uid, "error", "Stream error");
        }
        if text != last_status {
            session.status(&row.uid, state, text);
            last_status = text;
        }

        // Every device runs on its own clock. Drop the backlog of a slow one before the delay
        // becomes audible.
        let excess = trimmer.excess(cons.occupied_len(), Instant::now());
        if excess > 0 {
            cons.skip(excess);
            overruns = overruns.saturating_add(1);
        }
        let n = cons.occupied_len().min(scratch.len()) & !1;
        if n < 128 {
            thread::sleep(Duration::from_millis(2));
            continue;
        }
        cons.pop_slice(&mut scratch[..n]);
        // Keep emptying the queue while muted, so the sound is not late afterwards.
        if silent {
            if let Ok(mut meters) = session.meters.lock() {
                meters.remove(&row.uid);
            }
            continue;
        }

        let mut block = resampler.process_interleaved(&scratch[..n]);
        if block.is_empty() {
            continue;
        }
        delay_line.set_delay_ms(p.delay_ms);
        delay_line.process_stereo_in_place(&mut block);
        eq.set_gains(p.bass_db, p.treble_db);
        eq.process_stereo_in_place(&mut block);

        let master = f32::from_bits(session.master_volume.load(Ordering::Relaxed));
        let gain = (p.volume / 100.0) * (master / 100.0);
        let mut sum_sq = 0.0_f32;
        let mut max_abs = 0.0_f32;
        for frame in block.chunks_exact_mut(2) {
            let (l, r) = apply_channel_mode(frame[0], frame[1], p.channel_mode);
            frame[0] = soft_clip(l * gain);
            frame[1] = soft_clip(r * gain);
            sum_sq += frame[0] * frame[0] + frame[1] * frame[1];
            max_abs = max_abs.max(frame[0].abs()).max(frame[1].abs());
        }

        if last_meter.elapsed() >= Duration::from_millis(33) {
            peak = (peak * 0.92).max(max_abs);
            if let Ok(mut meters) = session.meters.lock() {
                meters.insert(
                    row.uid.clone(),
                    OutputMeterSample {
                        row_uid: row.uid.clone(),
                        rms: ((sum_sq / block.len() as f32).sqrt() * 3.5).min(1.0),
                        peak: peak.min(1.0),
                        underruns: sink.underruns(),
                        overruns,
                        queue_fill_pct: (cons.occupied_len() * 100 / 96_000) as u8,
                        latency_ms: sink.latency_ms() + p.delay_ms,
                    },
                );
            }
            last_meter = Instant::now();
        }

        if !sink.write(&block, &session.running) && session.active() {
            return session.status(&row.uid, "error", "Stream error");
        }
    }
}

/// CoreAudio on macOS, plain ALSA on Linux.
mod native {
    use super::*;

    fn is_loopback(name: &str) -> bool {
        let low = name.to_lowercase();
        ["blackhole", "loopback", "soundflower", "monitor"].iter().any(|k| low.contains(k))
    }

    fn describe(name: String, cfg: Option<cpal::SupportedStreamConfig>) -> AudioDeviceInfo {
        let sample_rate = cfg.as_ref().map_or(RATE, |c| c.sample_rate().0);
        let channels = cfg.as_ref().map_or(2, |c| c.channels());
        AudioDeviceInfo {
            id: name.clone(),
            kind: classify_device(&name).to_string(),
            name,
            sample_rate,
            channels,
            is_default: false,
            is_hfp: channels == 1 && sample_rate <= 16000,
            is_virtual_loopback: false,
            alias_ids: Vec::new(),
        }
    }

    /// Two headsets of the same model share one name. Number the later ones, so each has its own id.
    fn named(
        devices: Result<impl Iterator<Item = cpal::Device>, cpal::DevicesError>,
    ) -> Vec<(String, cpal::Device)> {
        let mut seen = HashMap::<String, u32>::new();
        let mut all = Vec::new();
        for device in devices.into_iter().flatten() {
            let Ok(name) = device.name() else { continue };
            let count = seen.entry(name.clone()).or_default();
            *count += 1;
            all.push((if *count > 1 { format!("{name} ({count})") } else { name }, device));
        }
        all
    }

    pub fn list_devices() -> DeviceInventory {
        let host = cpal::default_host();
        let default_out = host.default_output_device().and_then(|d| d.name().ok());

        let mut sources: Vec<AudioDeviceInfo> = Vec::new();
        for (name, dev) in named(host.input_devices()) {
            let mut info = describe(name, dev.default_input_config().ok());
            info.is_virtual_loopback = is_loopback(&info.id);
            if info.is_virtual_loopback && cfg!(target_os = "macos") {
                info.name = format!("{} (System Audio)", info.name);
            }
            sources.push(info);
        }
        // Never fall back to another input: that is usually the microphone, and playing it on
        // speakers makes a loud echo.
        let default_source_id = match sources.iter_mut().find(|s| s.is_virtual_loopback) {
            Some(source) => {
                source.is_default = true;
                source.id.clone()
            }
            None => String::new(),
        };

        let mut outputs: Vec<AudioDeviceInfo> = Vec::new();
        for (name, dev) in named(host.output_devices()) {
            let mut info = describe(name, dev.default_output_config().ok());
            info.is_default = Some(&info.id) == default_out.as_ref();
            outputs.push(info);
        }

        DeviceInventory {
            sources,
            outputs,
            default_source_id,
            os_platform: if cfg!(target_os = "macos") { "macos" } else { "linux" }.to_string(),
        }
    }

    fn find_input(id: &str) -> Option<cpal::Device> {
        let devices = named(cpal::default_host().input_devices());
        devices.into_iter().find(|(name, _)| name == id).map(|(_, device)| device)
    }

    pub fn source_rate(id: &str) -> u32 {
        find_input(id)
            .and_then(|d| d.default_input_config().ok())
            .map_or(RATE, |c| c.sample_rate().0)
    }

    pub fn capture(session: &Session, source_id: &str, mut fanout: Fanout) {
        let Some(dev) = find_input(source_id) else {
            return session.fail("Source device not found");
        };
        let Ok(cfg) = dev.default_input_config() else {
            return session.fail("Failed to read source config");
        };
        let channels = cfg.channels().max(1) as usize;
        let failed = Arc::new(AtomicBool::new(false));
        let failed_cb = failed.clone();
        let mut stereo = Vec::new();
        let stream = dev.build_input_stream(
            &cfg.into(),
            move |data: &[f32], _: &cpal::InputCallbackInfo| {
                stereo.clear();
                for frame in data.chunks_exact(channels) {
                    stereo.extend([frame[0], frame[(channels > 1) as usize]]);
                }
                fanout.push(&stereo);
            },
            move |_| failed_cb.store(true, Ordering::SeqCst),
            None,
        );
        let Ok(stream) = stream else {
            return session.fail("Failed to open source stream");
        };
        if stream.play().is_err() {
            return session.fail("Failed to start source stream");
        }
        while session.active() {
            if failed.load(Ordering::SeqCst) {
                session.fail("The source device stopped");
            }
            thread::sleep(Duration::from_millis(50));
        }
        // On macOS cpal keeps a stream running after it is dropped.
        let _ = stream.pause();
    }

    #[derive(Default)]
    struct Shared {
        failed: AtomicBool,
        underruns: AtomicU32,
        /// Samples the buffer may hold: the chosen buffer, or more if the device asks for a lot.
        limit: AtomicUsize,
    }

    pub struct CpalSink {
        stream: cpal::Stream,
        prod: ringbuf::HeapProd<f32>,
        shared: Arc<Shared>,
        rate: u32,
    }

    impl CpalSink {
        pub fn open(id: &str, buffer_ms: u32) -> Result<Self, OpenError> {
            let (_, dev) = named(cpal::default_host().output_devices())
                .into_iter()
                .find(|(name, _)| name == id)
                .ok_or(("offline", "Offline"))?;
            let cfg = dev.default_output_config().map_err(|_| ("error", "Init failed"))?;
            let rate = cfg.sample_rate().0;
            let channels = cfg.channels().max(1) as usize;
            let buffer = (rate * buffer_ms / 1000) as usize * 2;

            let shared = Arc::new(Shared::default());
            shared.limit.store(buffer, Ordering::Relaxed);
            let (prod, mut cons) = HeapRb::<f32>::new(96_000).split();
            let (cb, err) = (shared.clone(), shared.clone());
            let mut playing = false;
            let stream = dev
                .build_output_stream(
                    &cfg.into(),
                    move |data: &mut [f32], _: &cpal::OutputCallbackInfo| {
                        let wanted = data.len() / channels * 2;
                        let limit = buffer.max(wanted * 3).min(96_000);
                        cb.limit.store(limit, Ordering::Relaxed);
                        // Start with some sound in reserve, or every late block would crackle.
                        playing = playing || cons.occupied_len() >= limit * 2 / 3;
                        data.fill(0.0);
                        if !playing {
                            return;
                        }
                        for frame in data.chunks_exact_mut(channels) {
                            let mut lr = [0.0_f32; 2];
                            if cons.pop_slice(&mut lr) < 2 {
                                playing = false;
                                cb.underruns.fetch_add(1, Ordering::Relaxed);
                                return;
                            }
                            if let [l, r, ..] = frame {
                                (*l, *r) = (lr[0], lr[1]);
                            } else {
                                frame[0] = (lr[0] + lr[1]) * 0.5;
                            }
                        }
                    },
                    move |_| err.failed.store(true, Ordering::SeqCst),
                    None,
                )
                .map_err(|_| ("error", "Open failed"))?;
            stream.play().map_err(|_| ("error", "Start failed"))?;
            Ok(Self { stream, prod, shared, rate })
        }
    }

    impl Drop for CpalSink {
        fn drop(&mut self) {
            // On macOS cpal keeps a stream running after it is dropped.
            let _ = self.stream.pause();
        }
    }

    impl Sink for CpalSink {
        fn rate(&self) -> u32 {
            self.rate
        }

        fn latency_ms(&self) -> u32 {
            (self.shared.limit.load(Ordering::Relaxed) as u32 / 2) * 1000 / self.rate
        }

        fn underruns(&self) -> u32 {
            self.shared.underruns.load(Ordering::Relaxed)
        }

        fn alive(&self) -> bool {
            !self.shared.failed.load(Ordering::SeqCst)
        }

        fn write(&mut self, mut block: &[f32], running: &AtomicBool) -> bool {
            while !block.is_empty() {
                if !self.alive() || !running.load(Ordering::SeqCst) {
                    return false;
                }
                let limit = self.shared.limit.load(Ordering::Relaxed);
                let room = limit.saturating_sub(self.prod.occupied_len()) & !1;
                if room == 0 {
                    thread::sleep(Duration::from_millis(2));
                    continue;
                }
                let (now, later) = block.split_at(room.min(block.len()));
                self.prod.push_slice(now);
                block = later;
            }
            true
        }
    }
}

/// PulseAudio, or PipeWire through its PulseAudio interface, using the standard command line tools.
#[cfg(target_os = "linux")]
mod pulse {
    use super::*;
    use std::io::{Read, Write};
    use std::os::fd::AsRawFd;
    use std::process::{Child, ChildStdin, Command, Stdio};

    fn pactl(args: &[&str]) -> Option<String> {
        let out = Command::new("pactl").env("LC_ALL", "C").args(args).output().ok()?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
    }

    /// None when no sound server is running or its tools are not installed.
    pub fn list_devices() -> Option<DeviceInventory> {
        let info = pactl(&["info"])?;
        let default_sink =
            info.lines().find_map(|l| l.strip_prefix("Default Sink: ")).unwrap_or("").trim();
        let outputs = parse_sinks(&pactl(&["list", "sinks"])?, default_sink);
        if outputs.is_empty() {
            return None;
        }
        // Only the "monitor" of each output: other sources are microphones.
        let sources = outputs
            .iter()
            .map(|o| AudioDeviceInfo {
                id: format!("{}.monitor", o.id),
                name: format!("Monitor of {}", o.name),
                is_virtual_loopback: true,
                ..o.clone()
            })
            .collect::<Vec<_>>();
        let default_source_id =
            sources.iter().find(|s| s.is_default).or(sources.first())?.id.clone();
        Some(DeviceInventory {
            sources,
            outputs,
            default_source_id,
            os_platform: "linux".to_string(),
        })
    }

    pub(super) fn parse_sinks(listing: &str, default_sink: &str) -> Vec<AudioDeviceInfo> {
        let mut sinks = Vec::new();
        for block in listing.split("Sink #").skip(1) {
            let field = |key: &str| {
                block.lines().find_map(|l| l.trim_start().strip_prefix(key)).unwrap_or("").trim()
            };
            let id = field("Name:").to_string();
            if id.is_empty() {
                continue;
            }
            let name = match field("Description:") {
                "" => id.clone(),
                text => text.to_string(),
            };
            // For example "s16le 2ch 48000Hz"
            let mut spec = field("Sample Specification:").split_whitespace().skip(1);
            let channels =
                spec.next().and_then(|s| s.trim_end_matches("ch").parse().ok()).unwrap_or(2);
            let sample_rate =
                spec.next().and_then(|s| s.trim_end_matches("Hz").parse().ok()).unwrap_or(RATE);
            let kind = if id.starts_with("bluez") {
                "bt"
            } else if id.starts_with("alsa_output.usb") || id.contains("hdmi") {
                "ext"
            } else if id.starts_with("alsa_output.pci") || id.starts_with("alsa_output.platform") {
                "int"
            } else {
                classify_device(&name)
            };
            sinks.push(AudioDeviceInfo {
                is_default: id == default_sink,
                is_hfp: kind == "bt" && channels == 1 && sample_rate <= 16000,
                kind: kind.to_string(),
                id,
                name,
                sample_rate,
                channels,
                is_virtual_loopback: false,
                alias_ids: Vec::new(),
            });
        }
        sinks
    }

    fn stream(tool: &str, device: &str, latency_ms: u32) -> Command {
        let mut cmd = Command::new(tool);
        cmd.arg(format!("--device={device}"))
            .arg(format!("--rate={RATE}"))
            .arg(format!("--latency-msec={latency_ms}"))
            .args(["--raw", "--format=float32le", "--channels=2", "--client-name=SyncAll"])
            // A stream that moved to another device would play the sound there twice.
            .arg("--property=node.dont-reconnect=true")
            .stderr(Stdio::null());
        cmd
    }

    /// The default 64 KiB pipe holds 170 ms of sound. Shrink it to about 20 ms.
    fn shrink_pipe(fd: &impl AsRawFd) {
        unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_SETPIPE_SZ, 8192) };
    }

    /// Kill the tool when the session ends or its device goes away. This also ends a blocked read
    /// or write.
    fn supervise(session: &Session, mut child: Child, sink: String) -> Arc<AtomicBool> {
        let alive = Arc::new(AtomicBool::new(true));
        let (flag, running) = (alive.clone(), session.running.clone());
        thread::spawn(move || {
            let mut last_check = Instant::now();
            while running.load(Ordering::SeqCst) && matches!(child.try_wait(), Ok(None)) {
                thread::sleep(Duration::from_millis(30));
                if last_check.elapsed() < Duration::from_secs(1) {
                    continue;
                }
                last_check = Instant::now();
                let present = pactl(&["list", "short", "sinks"])
                    .is_none_or(|all| all.lines().any(|l| l.split('\t').nth(1) == Some(&*sink)));
                if !present {
                    break;
                }
            }
            flag.store(false, Ordering::SeqCst);
            let _ = child.kill();
            let _ = child.wait();
        });
        alive
    }

    pub fn capture(session: &Session, source_id: &str, mut fanout: Fanout) {
        let spawned = stream("parec", source_id, 20).stdout(Stdio::piped()).spawn();
        let Ok(mut child) = spawned else {
            return session.fail("Failed to open source stream");
        };
        let Some(mut out) = child.stdout.take() else {
            return session.fail("Failed to open source stream");
        };
        let sink = source_id.strip_suffix(".monitor").unwrap_or(source_id).to_string();
        supervise(session, child, sink);

        let mut bytes = [0_u8; 3840]; // 10 ms
        let mut filled = 0;
        let mut samples = Vec::with_capacity(bytes.len() / 4);
        while session.active() {
            match out.read(&mut bytes[filled..]) {
                Ok(0) | Err(_) => return session.fail("The source device stopped"),
                Ok(n) => filled += n,
            }
            let whole = filled / 8 * 8;
            samples.clear();
            samples.extend(
                bytes[..whole].chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])),
            );
            fanout.push(&samples);
            bytes.copy_within(whole..filled, 0);
            filled -= whole;
        }
    }

    pub struct PulseSink {
        stdin: ChildStdin,
        alive: Arc<AtomicBool>,
        latency_ms: u32,
    }

    impl PulseSink {
        pub fn open(session: &Session, id: &str) -> Result<Self, OpenError> {
            let mut child = stream("pacat", id, session.buffer_ms)
                .arg("--playback")
                .stdin(Stdio::piped())
                .spawn()
                .map_err(|_| ("error", "Open failed"))?;
            let stdin = child.stdin.take().ok_or(("error", "Open failed"))?;
            shrink_pipe(&stdin);
            let alive = supervise(session, child, id.to_string());
            Ok(Self { stdin, alive, latency_ms: session.buffer_ms + 20 })
        }
    }

    impl Sink for PulseSink {
        fn rate(&self) -> u32 {
            RATE
        }

        fn latency_ms(&self) -> u32 {
            self.latency_ms
        }

        /// The sound server does not tell.
        fn underruns(&self) -> u32 {
            0
        }

        fn alive(&self) -> bool {
            self.alive.load(Ordering::SeqCst)
        }

        fn write(&mut self, block: &[f32], _running: &AtomicBool) -> bool {
            let bytes: Vec<u8> = block.iter().flat_map(|s| s.to_le_bytes()).collect();
            self.stdin.write_all(&bytes).is_ok()
        }
    }

    /// Play a sound and wait until it has finished.
    pub fn play(id: &str, samples: &[f32]) -> Result<(), String> {
        let mut child = stream("pacat", id, 60)
            .arg("--playback")
            .stdin(Stdio::piped())
            .spawn()
            .map_err(|e| e.to_string())?;
        let bytes: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
        if let Some(mut stdin) = child.stdin.take() {
            stdin.write_all(&bytes).map_err(|e| e.to_string())?;
        }
        match child.wait() {
            Ok(status) if status.success() => Ok(()),
            _ => Err("The device could not play the test sound".into()),
        }
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn reads_bluetooth_and_built_in_outputs() {
            let listing = "Sink #1\n\tState: RUNNING\n\tName: alsa_output.pci-0000_00_1f.3.analog-stereo\n\tDescription: Built-in Audio Analog Stereo\n\tSample Specification: s32le 2ch 48000Hz\n\nSink #7\n\tState: IDLE\n\tName: bluez_output.02_00_00_00_00_01.1\n\tDescription: Studio Headphones\n\tSample Specification: s16le 2ch 44100Hz\n\tProperties:\n\t\tdevice.description = \"x\"\n";
            let sinks = super::parse_sinks(listing, "bluez_output.02_00_00_00_00_01.1");
            assert_eq!(sinks.len(), 2);
            assert_eq!((sinks[0].kind.as_str(), sinks[0].is_default), ("int", false));
            assert_eq!(sinks[1].name, "Studio Headphones");
            assert_eq!((sinks[1].kind.as_str(), sinks[1].is_default), ("bt", true));
            assert_eq!((sinks[1].sample_rate, sinks[1].channels), (44100, 2));
        }
    }
}
