// On Android the same steps run in the Kotlin plugin.
#![cfg_attr(target_os = "android", allow(dead_code))]

use rubato::{
    Resampler as RubatoResampler, SincFixedIn, SincInterpolationParameters, SincInterpolationType,
    WindowFunction,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum ChannelMode {
    #[default]
    Stereo,
    Mono,
    Left,
    Right,
}

/// Per-output stereo delay line backed by a pre-allocated circular buffer.
pub struct DelayLine {
    buf: Vec<f32>,
    write_pos: usize,
    delay_samples: usize,
    sample_rate: u32,
}

impl DelayLine {
    pub fn new(sample_rate: u32, max_delay_ms: u32) -> Self {
        let max_frames = ((sample_rate as u64 * max_delay_ms as u64) / 1000).max(1) as usize;
        Self {
            buf: vec![0.0; (max_frames + 1) * 2],
            write_pos: 0,
            delay_samples: 0,
            sample_rate,
        }
    }

    pub fn set_delay_ms(&mut self, ms: u32) {
        let frames = ((self.sample_rate as u64 * ms as u64) / 1000) as usize;
        let max_frames = (self.buf.len() / 2).saturating_sub(1);
        self.delay_samples = frames.min(max_frames) * 2;
    }

    pub fn process_stereo_in_place(&mut self, interleaved: &mut [f32]) {
        if self.delay_samples == 0 {
            return;
        }
        let len = self.buf.len();
        for sample in interleaved.iter_mut() {
            self.buf[self.write_pos] = *sample;
            let read_pos = (self.write_pos + len - self.delay_samples) % len;
            *sample = self.buf[read_pos];
            self.write_pos = (self.write_pos + 1) % len;
        }
    }
}

/// Simple 2-band (low-shelf 120 Hz, high-shelf 6 kHz) stereo tone control.
pub struct ToneEq {
    sample_rate: f32,
    bass_db: f32,
    treble_db: f32,
    // 1st-order shelving state per channel (L=0, R=1)
    low_z: [f32; 2],
    high_z: [f32; 2],
}

impl ToneEq {
    pub fn new(sample_rate: u32) -> Self {
        Self {
            sample_rate: sample_rate.max(8000) as f32,
            bass_db: 0.0,
            treble_db: 0.0,
            low_z: [0.0; 2],
            high_z: [0.0; 2],
        }
    }

    pub fn set_gains(&mut self, bass_db: f32, treble_db: f32) {
        self.bass_db = bass_db.clamp(-12.0, 12.0);
        self.treble_db = treble_db.clamp(-12.0, 12.0);
    }

    #[inline]
    pub fn process_stereo_in_place(&mut self, interleaved: &mut [f32]) {
        if self.bass_db.abs() < 0.05 && self.treble_db.abs() < 0.05 {
            return;
        }
        let lp_alpha = (2.0 * std::f32::consts::PI * 160.0 / self.sample_rate).clamp(0.001, 0.5);
        let hp_alpha = (2.0 * std::f32::consts::PI * 4500.0 / self.sample_rate).clamp(0.01, 0.9);
        let bass_gain = 10.0_f32.powf(self.bass_db / 20.0) - 1.0;
        let treble_gain = 10.0_f32.powf(self.treble_db / 20.0) - 1.0;

        for frame in interleaved.chunks_exact_mut(2) {
            for ch in 0..2 {
                let x = frame[ch];
                self.low_z[ch] += lp_alpha * (x - self.low_z[ch]);
                let low = self.low_z[ch];
                self.high_z[ch] += hp_alpha * (x - self.high_z[ch]);
                let high = x - self.high_z[ch];
                frame[ch] = x + low * bass_gain + high * treble_gain;
            }
        }
    }
}

/// Smooth soft-clipper limiter to prevent harsh digital clipping at >100%–150% volume.
#[inline]
pub fn soft_clip(sample: f32) -> f32 {
    let abs = sample.abs();
    if abs <= 0.85 {
        sample
    } else {
        let sign = sample.signum();
        let excess = abs - 0.85;
        sign * (0.85 + 0.15 * (excess / (excess + 0.15)))
    }
}

#[inline]
pub fn apply_channel_mode(l: f32, r: f32, mode: ChannelMode) -> (f32, f32) {
    match mode {
        ChannelMode::Stereo => (l, r),
        ChannelMode::Mono => {
            let m = (l + r) * 0.5;
            (m, m)
        }
        ChannelMode::Left => (l, l),
        ChannelMode::Right => (r, r),
    }
}

/// Stereo resampler using `rubato` SincFixedIn when rates differ.
pub struct StereoResampler {
    in_rate: u32,
    out_rate: u32,
    inner: Option<SincFixedIn<f32>>,
    in_buf: [Vec<f32>; 2],
}

impl StereoResampler {
    pub fn new(in_rate: u32, out_rate: u32) -> Self {
        if in_rate == out_rate || in_rate == 0 || out_rate == 0 {
            return Self {
                in_rate,
                out_rate,
                inner: None,
                in_buf: [Vec::new(), Vec::new()],
            };
        }
        let params = SincInterpolationParameters {
            sinc_len: 64,
            f_cutoff: 0.95,
            interpolation: SincInterpolationType::Linear,
            oversampling_factor: 128,
            window: WindowFunction::BlackmanHarris2,
        };
        let ratio = out_rate as f64 / in_rate as f64;
        let inner = SincFixedIn::<f32>::new(ratio, 2.0, params, 512, 2).ok();
        Self {
            in_rate,
            out_rate,
            inner,
            in_buf: [Vec::with_capacity(1024), Vec::with_capacity(1024)],
        }
    }

    pub fn process_interleaved(&mut self, input: &[f32]) -> Vec<f32> {
        if self.in_rate == self.out_rate || input.len() < 2 {
            return input.to_vec();
        }
        let Some(ref mut resampler) = self.inner else {
            return input.to_vec();
        };

        for frame in input.chunks_exact(2) {
            self.in_buf[0].push(frame[0]);
            self.in_buf[1].push(frame[1]);
        }

        let mut out = Vec::new();
        while self.in_buf[0].len() >= 512 {
            let chunk = [
                self.in_buf[0][..512].to_vec(),
                self.in_buf[1][..512].to_vec(),
            ];
            self.in_buf[0].drain(..512);
            self.in_buf[1].drain(..512);
            if let Ok(resampled) = resampler.process(&chunk, None) {
                let n = resampled[0].len().min(resampled[1].len());
                out.reserve(n * 2);
                for i in 0..n {
                    out.push(resampled[0][i]);
                    out.push(resampled[1][i]);
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delay_line_shifts_signal_by_requested_ms() {
        let mut dl = DelayLine::new(1000, 100);
        dl.set_delay_ms(10); // 10 frames = 20 samples
        let mut buf = vec![0.0_f32; 40];
        buf[0] = 1.0;
        buf[1] = -1.0;
        dl.process_stereo_in_place(&mut buf);
        assert_eq!(buf[0], 0.0);
        assert_eq!(buf[20], 1.0);
        assert_eq!(buf[21], -1.0);
    }

    #[test]
    fn resampler_converts_44100_to_48000() {
        let mut rs = StereoResampler::new(44100, 48000);
        let input = vec![0.25_f32; 1024 * 2];
        let output = rs.process_interleaved(&input);
        assert!(!output.is_empty());
        let out_frames = output.len() / 2;
        assert!(out_frames > 1024);
    }

    #[test]
    fn soft_clipper_caps_above_unity() {
        assert_eq!(soft_clip(0.5), 0.5);
        assert!(soft_clip(1.5) <= 1.0);
        assert!(soft_clip(-1.5) >= -1.0);
    }
}
