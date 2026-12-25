//! Lightweight zero-latency DSP helpers: volume/gain, mute, channel conversion,
//! RMS level metering, clipping detection, and 44.1 kHz <-> 48 kHz linear resampling.

/// Live audio processing controls (volume, gain, mute).
#[derive(Debug, Clone, Copy)]
pub struct AudioGainParams {
    /// Linear volume multiplier `0.0..=2.0`.
    pub volume: f32,
    /// Additional gain in dB `-12.0..=+12.0`.
    pub gain_db: f32,
    pub muted: bool,
}

impl Default for AudioGainParams {
    fn default() -> Self {
        Self {
            volume: 1.0,
            gain_db: 0.0,
            muted: false,
        }
    }
}

impl AudioGainParams {
    pub fn effective_multiplier(&self) -> f32 {
        if self.muted || self.volume <= 0.0 {
            return 0.0;
        }
        let db_lin = 10.0f32.powf(self.gain_db.clamp(-12.0, 12.0) / 20.0);
        self.volume.clamp(0.0, 2.0) * db_lin
    }
}

/// Applies volume/gain/mute in-place, clamps to `[-1.0, 1.0]`, and returns `(rms, clipped)`.
pub fn process_pcm_f32(samples: &mut [f32], params: AudioGainParams) -> (f32, bool) {
    if samples.is_empty() {
        return (0.0, false);
    }
    let mult = params.effective_multiplier();
    if mult == 0.0 {
        samples.fill(0.0);
        return (0.0, false);
    }

    let mut sum_sq = 0.0f64;
    let mut clipped = false;
    for s in samples.iter_mut() {
        let mut v = *s * mult;
        if v > 1.0 {
            v = 1.0;
            clipped = true;
        } else if v < -1.0 {
            v = -1.0;
            clipped = true;
        }
        *s = v;
        sum_sq += (v as f64) * (v as f64);
    }
    let rms = (sum_sq / samples.len() as f64).sqrt() as f32;
    (rms, clipped)
}

/// Computes RMS amplitude in `[0.0, 1.0]` without modifying samples.
pub fn compute_rms_f32(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f64 = samples.iter().map(|&s| (s as f64) * (s as f64)).sum();
    (sum_sq / samples.len() as f64).sqrt().clamp(0.0, 1.0) as f32
}

/// Converts interleaved PCM f32 between Mono (1 ch) and Stereo (2 ch).
pub fn convert_channels_f32(input: &[f32], in_channels: u8, out_channels: u8) -> Vec<f32> {
    if in_channels == out_channels {
        return input.to_vec();
    }
    match (in_channels, out_channels) {
        (2, 1) => input
            .chunks_exact(2)
            .map(|lr| 0.5 * (lr[0] + lr[1]))
            .collect(),
        (1, 2) => {
            let mut out = Vec::with_capacity(input.len() * 2);
            for &s in input {
                out.push(s);
                out.push(s);
            }
            out
        }
        _ => input.to_vec(),
    }
}

/// Resamples interleaved float PCM cleanly between `in_rate` and `out_rate` (e.g., 44.1 kHz <-> 48 kHz)
/// using linear interpolation for minimal latency (< 0.1 ms overhead).
pub fn resample_interleaved_f32(
    input: &[f32],
    channels: usize,
    in_rate: u32,
    out_rate: u32,
    out_frames: usize,
) -> Vec<f32> {
    if in_rate == out_rate || channels == 0 {
        return input.to_vec();
    }
    let in_frames = input.len() / channels;
    if in_frames == 0 || out_frames == 0 {
        return vec![0.0; out_frames * channels];
    }

    let mut out = vec![0.0f32; out_frames * channels];
    let ratio = (in_frames as f64) / (out_frames as f64);

    for f in 0..out_frames {
        let src_pos = (f as f64) * ratio;
        let idx0 = (src_pos.floor() as usize).min(in_frames - 1);
        let idx1 = (idx0 + 1).min(in_frames - 1);
        let frac = (src_pos - idx0 as f64) as f32;

        for ch in 0..channels {
            let s0 = input[idx0 * channels + ch];
            let s1 = input[idx1 * channels + ch];
            out[f * channels + ch] = s0 + (s1 - s0) * frac;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volume_mute_clipping_and_resample_work() {
        let mut buf = vec![0.6f32, -0.6, 0.8, -0.8];
        let (rms, clipped) = process_pcm_f32(
            &mut buf,
            AudioGainParams {
                volume: 1.5,
                gain_db: 0.0,
                muted: false,
            },
        );
        assert!(clipped);
        assert!(rms > 0.8);
        assert_eq!(buf[2], 1.0);
        assert_eq!(buf[3], -1.0);

        let (rms_muted, clipped_muted) = process_pcm_f32(
            &mut buf,
            AudioGainParams {
                volume: 1.0,
                gain_db: 0.0,
                muted: true,
            },
        );
        assert_eq!(rms_muted, 0.0);
        assert!(!clipped_muted);
        assert!(buf.iter().all(|&x| x == 0.0));

        // 44.1 kHz (882 frames) -> 48 kHz (960 frames) stereo
        let src = vec![0.25f32; 882 * 2];
        let resampled = resample_interleaved_f32(&src, 2, 44_100, 48_000, 960);
        assert_eq!(resampled.len(), 960 * 2);
        assert!((resampled[100] - 0.25).abs() < 1e-4);
    }
}
