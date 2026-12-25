//! WaveLink modular audio engine:
//! - Native Linux PipeWire audio capture (system sink monitor & desktop microphone)
//! - Native Linux PipeWire virtual microphone source ("WaveLink Virtual Microphone")
//! - Cross-platform CPAL audio playback sink
//! - Native system `libopus` encoding & decoding with FEC and Packet Loss Concealment (PLC)
//! - Adaptive jitter buffer with reordering, late-drop, underrun recovery, and RFC 3550 jitter tracking
//! - Lock-free real-time diagnostics metrics.

pub mod buffering;
pub mod capture;
pub mod decoding;
pub mod devices;
pub mod encoding;
pub mod engine;
pub mod error;
pub mod metrics;
pub mod playback;
pub mod processing;

pub use buffering::{AdaptiveJitterBuffer, BufferedPacket, JitterBufferStats, JitterPopResult};
pub use capture::{AudioCapture, CaptureRequest, CaptureSourceKind};
pub use decoding::AudioDecoder;
pub use devices::{AudioDeviceInfo, AudioDeviceKind, AudioDeviceManager, AudioDeviceSnapshot};
pub use encoding::AudioEncoder;
pub use engine::{AudioEngine, EncodedPacketCallback, PcmFrameCallback};
pub use error::{AudioError, Result};
pub use metrics::{AudioMetrics, AudioMetricsSnapshot, EngineState};
pub use playback::{AudioPlaybackSink, CpalAudioOutput, PipeWireVirtualMic};
pub use processing::AudioGainParams;
