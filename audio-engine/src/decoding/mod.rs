//! Real libopus FFI decoder with native Packet Loss Concealment (PLC) and FEC support.

use crate::error::{AudioError, Result};
use crate::processing::resample_interleaved_f32;
use std::ffi::{c_float, c_int, c_uchar};
use wavelink_protocol::AudioConfig;

#[repr(C)]
pub(crate) struct OpusDecoderOpaque {
    _private: [u8; 0],
}

const OPUS_OK: c_int = 0;

extern "C" {
    fn opus_decoder_create(fs: i32, channels: c_int, error: *mut c_int) -> *mut OpusDecoderOpaque;
    fn opus_decoder_destroy(st: *mut OpusDecoderOpaque);
    fn opus_decode_float(
        st: *mut OpusDecoderOpaque,
        data: *const c_uchar,
        len: i32,
        pcm: *mut c_float,
        frame_size: c_int,
        decode_fec: c_int,
    ) -> i32;
}

/// Real Opus decoder supporting 16/24/44.1/48 kHz, Mono/Stereo, FEC recovery, and native PLC.
pub struct AudioDecoder {
    raw: *mut OpusDecoderOpaque,
    config: AudioConfig,
}

unsafe impl Send for AudioDecoder {}

impl Drop for AudioDecoder {
    fn drop(&mut self) {
        if !self.raw.is_null() {
            unsafe { opus_decoder_destroy(self.raw) };
            self.raw = std::ptr::null_mut();
        }
    }
}

impl AudioDecoder {
    pub fn new(config: AudioConfig) -> Result<Self> {
        config.validate()?;
        let opus_sr = config.opus_sample_rate() as i32;
        let channels = config.channels as c_int;
        let mut err: c_int = 0;
        let raw = unsafe { opus_decoder_create(opus_sr, channels, &mut err) };
        if raw.is_null() || err != OPUS_OK {
            return Err(AudioError::Opus {
                code: err,
                message: "opus_decoder_create failed".into(),
            });
        }
        Ok(Self { raw, config })
    }

    pub fn config(&self) -> &AudioConfig {
        &self.config
    }

    /// Decodes a compressed Opus packet into interleaved PCM float samples at `config.sample_rate`.
    pub fn decode_f32(&mut self, opus_packet: &[u8], decode_fec: bool) -> Result<Vec<f32>> {
        let ch = self.config.channels as usize;
        let opus_samples = self.config.opus_frame_samples_per_channel();
        let mut pcm = vec![0.0f32; opus_samples * ch];

        let decoded_samples = unsafe {
            opus_decode_float(
                self.raw,
                opus_packet.as_ptr(),
                opus_packet.len() as i32,
                pcm.as_mut_ptr(),
                opus_samples as c_int,
                if decode_fec { 1 } else { 0 },
            )
        };
        if decoded_samples < 0 {
            return Err(AudioError::Opus {
                code: decoded_samples,
                message: "opus_decode_float failed".into(),
            });
        }
        pcm.truncate(decoded_samples as usize * ch);

        if self.config.sample_rate != self.config.opus_sample_rate() {
            let out_frames = self.config.pcm_frame_samples_per_channel();
            Ok(resample_interleaved_f32(
                &pcm,
                ch,
                self.config.opus_sample_rate(),
                self.config.sample_rate,
                out_frames,
            ))
        } else {
            Ok(pcm)
        }
    }

    /// Invokes native Opus Packet Loss Concealment (PLC) for a missing frame (`data = NULL`).
    pub fn decode_plc_f32(&mut self) -> Result<Vec<f32>> {
        let ch = self.config.channels as usize;
        let opus_samples = self.config.opus_frame_samples_per_channel();
        let mut pcm = vec![0.0f32; opus_samples * ch];

        let decoded_samples = unsafe {
            opus_decode_float(
                self.raw,
                std::ptr::null(),
                0,
                pcm.as_mut_ptr(),
                opus_samples as c_int,
                0,
            )
        };
        if decoded_samples < 0 {
            return Err(AudioError::Opus {
                code: decoded_samples,
                message: "opus_decode_float (PLC) failed".into(),
            });
        }
        pcm.truncate(decoded_samples as usize * ch);

        if self.config.sample_rate != self.config.opus_sample_rate() {
            let out_frames = self.config.pcm_frame_samples_per_channel();
            Ok(resample_interleaved_f32(
                &pcm,
                ch,
                self.config.opus_sample_rate(),
                self.config.sample_rate,
                out_frames,
            ))
        } else {
            Ok(pcm)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::encoding::AudioEncoder;
    use wavelink_protocol::{SUPPORTED_BITRATES, SUPPORTED_CHANNELS, SUPPORTED_SAMPLE_RATES};

    #[test]
    fn opus_roundtrip_across_all_supported_formats_and_plc() {
        for &sr in &SUPPORTED_SAMPLE_RATES {
            for &ch in &SUPPORTED_CHANNELS {
                let cfg = AudioConfig {
                    sample_rate: sr,
                    channels: ch,
                    bitrate_bps: 128_000,
                    frame_duration_ms: 20,
                    ..AudioConfig::default()
                };
                let mut enc = AudioEncoder::new(cfg.clone(), false).unwrap();
                let mut dec = AudioDecoder::new(cfg.clone()).unwrap();

                // Generate a real 440 Hz sine wave frame
                let frames = cfg.pcm_frame_samples_per_channel();
                let mut pcm = Vec::with_capacity(frames * ch as usize);
                for i in 0..frames {
                    let s = (2.0 * std::f32::consts::PI * 440.0 * i as f32 / sr as f32).sin() * 0.5;
                    for _ in 0..ch {
                        pcm.push(s);
                    }
                }

                // Warm up two frames for Opus filter convergence
                let pkt1 = enc.encode_f32(&pcm).unwrap();
                assert!(!pkt1.is_empty());
                let out1 = dec.decode_f32(&pkt1, false).unwrap();
                assert_eq!(out1.len(), pcm.len());

                let pkt2 = enc.encode_f32(&pcm).unwrap();
                let out2 = dec.decode_f32(&pkt2, false).unwrap();
                let energy: f32 = out2.iter().map(|x| x * x).sum();
                assert!(energy > 0.1, "decoded sine energy too low for {sr}Hz/{ch}ch");

                // Verify PLC generates valid concealed audio frame
                let plc = dec.decode_plc_f32().unwrap();
                assert_eq!(plc.len(), pcm.len());
            }
        }

        // Verify all bitrate presets
        let mut enc = AudioEncoder::new(AudioConfig::default(), false).unwrap();
        for &br in &SUPPORTED_BITRATES {
            enc.set_bitrate(br).unwrap();
        }
    }
}
