//! Real libopus FFI encoder linked natively against system `libopus` (`opus >= 1.3`).

use crate::error::{AudioError, Result};
use crate::processing::resample_interleaved_f32;
use std::ffi::{c_float, c_int, c_uchar};
use wavelink_protocol::{AudioConfig, LatencyPreset, MAX_AUDIO_PAYLOAD_LEN};

#[repr(C)]
pub(crate) struct OpusEncoderOpaque {
    _private: [u8; 0],
}

const OPUS_OK: c_int = 0;
const OPUS_APPLICATION_VOIP: c_int = 2048;
const OPUS_APPLICATION_AUDIO: c_int = 2049;
const OPUS_APPLICATION_RESTRICTED_LOWDELAY: c_int = 2051;

const OPUS_SET_BITRATE_REQUEST: c_int = 4002;
const OPUS_SET_VBR_REQUEST: c_int = 4006;
const OPUS_SET_INBAND_FEC_REQUEST: c_int = 4012;
const OPUS_SET_PACKET_LOSS_PERC_REQUEST: c_int = 4014;
const OPUS_SET_DTX_REQUEST: c_int = 4016;
const OPUS_SET_SIGNAL_REQUEST: c_int = 4024;
const OPUS_SIGNAL_VOICE: c_int = 3001;
const OPUS_SIGNAL_MUSIC: c_int = 3002;

extern "C" {
    fn opus_encoder_create(
        fs: i32,
        channels: c_int,
        application: c_int,
        error: *mut c_int,
    ) -> *mut OpusEncoderOpaque;
    fn opus_encoder_destroy(st: *mut OpusEncoderOpaque);
    fn opus_encode_float(
        st: *mut OpusEncoderOpaque,
        pcm: *const c_float,
        frame_size: c_int,
        data: *mut c_uchar,
        max_data_bytes: i32,
    ) -> i32;
    fn opus_encoder_ctl(st: *mut OpusEncoderOpaque, request: c_int, ...) -> c_int;
}

/// Real Opus encoder supporting 16/24/44.1/48 kHz, Mono/Stereo, 32-256 kbps, FEC, and dynamic bitrate.
pub struct AudioEncoder {
    raw: *mut OpusEncoderOpaque,
    config: AudioConfig,
}

// Safety: OpusEncoderOpaque holds self-contained heap state and is exclusively owned by AudioEncoder.
unsafe impl Send for AudioEncoder {}

impl Drop for AudioEncoder {
    fn drop(&mut self) {
        if !self.raw.is_null() {
            unsafe { opus_encoder_destroy(self.raw) };
            self.raw = std::ptr::null_mut();
        }
    }
}

impl AudioEncoder {
    pub fn new(config: AudioConfig, voice_optimized: bool) -> Result<Self> {
        config.validate()?;
        let opus_sr = config.opus_sample_rate() as i32;
        let channels = config.channels as c_int;
        let application = if voice_optimized {
            OPUS_APPLICATION_VOIP
        } else if config.preset == LatencyPreset::LowLatency {
            OPUS_APPLICATION_RESTRICTED_LOWDELAY
        } else {
            OPUS_APPLICATION_AUDIO
        };

        let mut err: c_int = 0;
        let raw = unsafe { opus_encoder_create(opus_sr, channels, application, &mut err) };
        if raw.is_null() || err != OPUS_OK {
            return Err(AudioError::Opus {
                code: err,
                message: "opus_encoder_create failed".into(),
            });
        }

        let mut enc = Self { raw, config };
        enc.set_bitrate(enc.config.bitrate_bps)?;
        enc.configure_defaults(voice_optimized)?;
        Ok(enc)
    }

    fn configure_defaults(&mut self, voice_optimized: bool) -> Result<()> {
        unsafe {
            let r1 = opus_encoder_ctl(self.raw, OPUS_SET_VBR_REQUEST, 1 as c_int);
            let r2 = opus_encoder_ctl(self.raw, OPUS_SET_INBAND_FEC_REQUEST, 1 as c_int);
            let r3 = opus_encoder_ctl(self.raw, OPUS_SET_PACKET_LOSS_PERC_REQUEST, 5 as c_int);
            let r4 = opus_encoder_ctl(self.raw, OPUS_SET_DTX_REQUEST, 0 as c_int);
            let signal = if voice_optimized {
                OPUS_SIGNAL_VOICE
            } else {
                OPUS_SIGNAL_MUSIC
            };
            let r5 = opus_encoder_ctl(self.raw, OPUS_SET_SIGNAL_REQUEST, signal);
            for r in [r1, r2, r3, r4, r5] {
                if r != OPUS_OK {
                    return Err(AudioError::Opus {
                        code: r,
                        message: "opus_encoder_ctl failed during setup".into(),
                    });
                }
            }
        }
        Ok(())
    }

    pub fn set_bitrate(&mut self, bitrate_bps: u32) -> Result<()> {
        let clamped = bitrate_bps.clamp(16_000, 510_000) as c_int;
        let rc = unsafe { opus_encoder_ctl(self.raw, OPUS_SET_BITRATE_REQUEST, clamped) };
        if rc != OPUS_OK {
            return Err(AudioError::Opus {
                code: rc,
                message: format!("failed to set Opus bitrate to {clamped}"),
            });
        }
        self.config.bitrate_bps = bitrate_bps;
        Ok(())
    }

    pub fn set_expected_packet_loss_perc(&mut self, perc: u8) -> Result<()> {
        let val = (perc.min(50)) as c_int;
        let rc = unsafe { opus_encoder_ctl(self.raw, OPUS_SET_PACKET_LOSS_PERC_REQUEST, val) };
        if rc != OPUS_OK {
            return Err(AudioError::Opus {
                code: rc,
                message: "failed to update Opus packet loss percentage".into(),
            });
        }
        Ok(())
    }

    pub fn config(&self) -> &AudioConfig {
        &self.config
    }

    /// Encodes one interleaved PCM float frame at `config.sample_rate` into a compressed Opus packet.
    /// Automatically resamples 44.1 kHz -> 48 kHz when configured for 44.1 kHz.
    pub fn encode_f32(&mut self, pcm_interleaved: &[f32]) -> Result<Vec<u8>> {
        let ch = self.config.channels as usize;
        let expected_in = self.config.pcm_frame_samples_per_channel() * ch;
        if pcm_interleaved.len() != expected_in {
            return Err(AudioError::InvalidFrameSize {
                expected: expected_in,
                actual: pcm_interleaved.len(),
            });
        }

        let opus_frame_samples = self.config.opus_frame_samples_per_channel();
        let resampled_owned;
        let encode_slice: &[f32] = if self.config.sample_rate != self.config.opus_sample_rate() {
            resampled_owned = resample_interleaved_f32(
                pcm_interleaved,
                ch,
                self.config.sample_rate,
                self.config.opus_sample_rate(),
                opus_frame_samples,
            );
            &resampled_owned
        } else {
            pcm_interleaved
        };

        let mut out = vec![0u8; MAX_AUDIO_PAYLOAD_LEN];
        let written = unsafe {
            opus_encode_float(
                self.raw,
                encode_slice.as_ptr(),
                opus_frame_samples as c_int,
                out.as_mut_ptr(),
                out.len() as i32,
            )
        };
        if written < 0 {
            return Err(AudioError::Opus {
                code: written,
                message: "opus_encode_float failed".into(),
            });
        }
        out.truncate(written as usize);
        Ok(out)
    }
}
