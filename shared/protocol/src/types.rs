//! Shared domain enums and validated configuration types.

use crate::constants::{
    SUPPORTED_BITRATES, SUPPORTED_CHANNELS, SUPPORTED_FRAME_DURATIONS_MS, SUPPORTED_SAMPLE_RATES,
};
use crate::error::{ProtocolError, Result};
use serde::{Deserialize, Serialize};

/// Operating system / device platform.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Platform {
    Linux,
    Android,
    Windows,
    Macos,
}

impl Platform {
    /// Returns the desktop `Platform` corresponding to the compiled host OS.
    pub fn current_desktop() -> Self {
        #[cfg(target_os = "windows")]
        {
            Platform::Windows
        }
        #[cfg(target_os = "macos")]
        {
            Platform::Macos
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        {
            Platform::Linux
        }
    }

    pub fn as_txt_str(self) -> &'static str {
        match self {
            Platform::Linux => "linux",
            Platform::Android => "android",
            Platform::Windows => "windows",
            Platform::Macos => "macos",
        }
    }

    pub fn from_txt_str(s: &str) -> Option<Self> {
        match s {
            "linux" => Some(Platform::Linux),
            "android" => Some(Platform::Android),
            "windows" => Some(Platform::Windows),
            "macos" => Some(Platform::Macos),
            _ => None,
        }
    }
}

/// Capabilities advertised by a WaveLink peer (strictly non-private).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Capability {
    /// Captures computer system audio (e.g., PipeWire sink monitor).
    SysCap,
    /// Captures local microphone audio.
    MicCap,
    /// Captures Android playback audio via MediaProjection (subject to DRM/policy).
    AppCap,
    /// Plays received audio streams to speakers/headphones.
    Play,
    /// Exposes received audio as a virtual microphone input device.
    VirtMic,
    /// Supports simultaneous two-way audio streaming.
    Duplex,
}

impl Capability {
    pub fn as_txt_token(self) -> &'static str {
        match self {
            Capability::SysCap => "sys_cap",
            Capability::MicCap => "mic_cap",
            Capability::AppCap => "app_cap",
            Capability::Play => "play",
            Capability::VirtMic => "virt_mic",
            Capability::Duplex => "duplex",
        }
    }

    pub fn from_txt_token(s: &str) -> Option<Self> {
        match s.trim() {
            "sys_cap" => Some(Capability::SysCap),
            "mic_cap" => Some(Capability::MicCap),
            "app_cap" => Some(Capability::AppCap),
            "play" => Some(Capability::Play),
            "virt_mic" => Some(Capability::VirtMic),
            "duplex" => Some(Capability::Duplex),
            _ => None,
        }
    }
}

/// Device availability reported in discovery & UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceAvailability {
    Available,
    Connecting,
    Connected,
    Busy,
    Unavailable,
}

impl DeviceAvailability {
    pub fn as_txt_str(self) -> &'static str {
        match self {
            DeviceAvailability::Busy | DeviceAvailability::Connected => "busy",
            _ => "avail",
        }
    }

    pub fn from_txt_str(s: &str) -> Self {
        match s {
            "busy" => DeviceAvailability::Busy,
            _ => DeviceAvailability::Available,
        }
    }
}

/// Five supported audio streaming modes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StreamMode {
    /// Mode A: Desktop system audio -> Android output.
    DesktopToAndroid,
    /// Mode B: Android microphone -> Desktop virtual microphone input.
    AndroidMicToDesktop,
    /// Mode C: Android playback capture (MediaProjection) -> Desktop output.
    AndroidAudioToDesktop,
    /// Mode D: Desktop microphone -> Android output.
    DesktopMicToAndroid,
    /// Mode E: Simultaneous two-way full-duplex streaming.
    TwoWay,
}

/// Audio stream direction identifier carried in bits 0..1 of `AUDIO_PACKET.stream_flags`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum AudioStreamId {
    DesktopSystemToAndroid = 0,
    AndroidMicToDesktop = 1,
    DesktopMicToAndroid = 2,
    AndroidAppToDesktop = 3,
}

impl AudioStreamId {
    pub fn from_u8(val: u8) -> Result<Self> {
        match val & 0x03 {
            0 => Ok(AudioStreamId::DesktopSystemToAndroid),
            1 => Ok(AudioStreamId::AndroidMicToDesktop),
            2 => Ok(AudioStreamId::DesktopMicToAndroid),
            3 => Ok(AudioStreamId::AndroidAppToDesktop),
            other => Err(ProtocolError::InvalidStreamId(other)),
        }
    }

    /// Returns `true` when this stream travels from server (Desktop) to client (Android).
    pub fn is_server_to_client(self) -> bool {
        matches!(
            self,
            AudioStreamId::DesktopSystemToAndroid | AudioStreamId::DesktopMicToAndroid
        )
    }
}

/// Latency and jitter buffer presets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LatencyPreset {
    LowLatency,
    Balanced,
    HighQuality,
    Custom,
}

impl LatencyPreset {
    /// Returns `(min_ms, target_ms, max_ms)` jitter buffer bounds for this preset.
    pub fn buffer_bounds_ms(self, custom_ms: Option<u16>) -> (u16, u16, u16) {
        match self {
            LatencyPreset::LowLatency => (10, 20, 60),
            LatencyPreset::Balanced => (20, 40, 120),
            LatencyPreset::HighQuality => (40, 80, 240),
            LatencyPreset::Custom => {
                let target = custom_ms.unwrap_or(40).clamp(10, 300);
                let min = (target / 2).max(10);
                let max = (target.saturating_mul(3)).clamp(target, 400);
                (min, target, max)
            }
        }
    }
}

/// Negotiated Opus audio format configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioConfig {
    pub sample_rate: u32,
    pub channels: u8,
    pub bitrate_bps: u32,
    pub frame_duration_ms: u16,
    pub preset: LatencyPreset,
    #[serde(default)]
    pub custom_buffer_ms: Option<u16>,
    #[serde(default = "default_true")]
    pub auto_bitrate: bool,
}

fn default_true() -> bool {
    true
}

impl Default for AudioConfig {
    fn default() -> Self {
        Self {
            sample_rate: 48_000,
            channels: 2,
            bitrate_bps: 128_000,
            frame_duration_ms: 20,
            preset: LatencyPreset::Balanced,
            custom_buffer_ms: None,
            auto_bitrate: true,
        }
    }
}

impl AudioConfig {
    /// Validates sample rate, channel count, bitrate, frame duration, and custom buffer bounds.
    pub fn validate(&self) -> Result<()> {
        if !SUPPORTED_SAMPLE_RATES.contains(&self.sample_rate) {
            return Err(ProtocolError::InvalidAudioConfig(format!(
                "unsupported sample rate: {} Hz",
                self.sample_rate
            )));
        }
        if !SUPPORTED_CHANNELS.contains(&self.channels) {
            return Err(ProtocolError::InvalidAudioConfig(format!(
                "unsupported channel count: {}",
                self.channels
            )));
        }
        if !SUPPORTED_BITRATES.contains(&self.bitrate_bps) {
            return Err(ProtocolError::InvalidAudioConfig(format!(
                "unsupported bitrate: {} bps",
                self.bitrate_bps
            )));
        }
        if !SUPPORTED_FRAME_DURATIONS_MS.contains(&self.frame_duration_ms) {
            return Err(ProtocolError::InvalidAudioConfig(format!(
                "unsupported frame duration: {} ms",
                self.frame_duration_ms
            )));
        }
        if let Some(custom) = self.custom_buffer_ms {
            if !(10..=300).contains(&custom) {
                return Err(ProtocolError::InvalidAudioConfig(format!(
                    "custom buffer {} ms out of range 10..=300",
                    custom
                )));
            }
        }
        Ok(())
    }

    /// Returns the actual RFC 6716 Opus internal sample rate.
    /// For 44.1 kHz streams, WaveLink resamples transparently at 48 kHz for Opus.
    pub fn opus_sample_rate(&self) -> u32 {
        match self.sample_rate {
            44_100 => 48_000,
            other => other,
        }
    }

    /// Samples per channel in one Opus frame at the Opus internal sample rate.
    pub fn opus_frame_samples_per_channel(&self) -> usize {
        (self.opus_sample_rate() as usize * self.frame_duration_ms as usize) / 1000
    }

    /// Samples per channel in one PCM frame at the requested nominal sample rate.
    pub fn pcm_frame_samples_per_channel(&self) -> usize {
        (self.sample_rate as usize * self.frame_duration_ms as usize) / 1000
    }
}

/// Wire message type codes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum MessageType {
    Discover = 0x01,
    DiscoverResponse = 0x02,
    Hello = 0x10,
    HelloAck = 0x11,
    PairRequest = 0x12,
    PairResponse = 0x13,
    Authenticate = 0x14,
    AuthenticateResult = 0x15,
    SessionStart = 0x20,
    SessionStartAck = 0x21,
    SessionStop = 0x22,
    AudioConfig = 0x23,
    AudioConfigAck = 0x24,
    ControlUpdate = 0x25,
    Heartbeat = 0x30,
    Ping = 0x31,
    Pong = 0x32,
    Disconnect = 0x3F,
    Error = 0xFF,
}

impl MessageType {
    pub fn from_u8(byte: u8) -> Result<Self> {
        match byte {
            0x01 => Ok(MessageType::Discover),
            0x02 => Ok(MessageType::DiscoverResponse),
            0x10 => Ok(MessageType::Hello),
            0x11 => Ok(MessageType::HelloAck),
            0x12 => Ok(MessageType::PairRequest),
            0x13 => Ok(MessageType::PairResponse),
            0x14 => Ok(MessageType::Authenticate),
            0x15 => Ok(MessageType::AuthenticateResult),
            0x20 => Ok(MessageType::SessionStart),
            0x21 => Ok(MessageType::SessionStartAck),
            0x22 => Ok(MessageType::SessionStop),
            0x23 => Ok(MessageType::AudioConfig),
            0x24 => Ok(MessageType::AudioConfigAck),
            0x25 => Ok(MessageType::ControlUpdate),
            0x30 => Ok(MessageType::Heartbeat),
            0x31 => Ok(MessageType::Ping),
            0x32 => Ok(MessageType::Pong),
            0x3F => Ok(MessageType::Disconnect),
            0xFF => Ok(MessageType::Error),
            other => Err(ProtocolError::UnknownMessageType(other)),
        }
    }
}

/// Standardized protocol error codes exchanged over the wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum WireErrorCode {
    ProtocolMismatch,
    MalformedPacket,
    RateLimited,
    Unauthorized,
    PairingRequired,
    PairingFailed,
    PairingExpired,
    IdentityChanged,
    DeviceRevoked,
    UnsupportedCodec,
    AudioDeviceUnavailable,
    SessionBusy,
    InternalError,
}
