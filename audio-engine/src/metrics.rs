//! Real-time atomic audio & network diagnostics metrics (zero fake or hardcoded statistics).

use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicI32, AtomicU32, AtomicU64, Ordering};
use std::time::Instant;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EngineState {
    Idle,
    Starting,
    Streaming,
    Paused,
    Reconnecting,
    Error,
}

/// Snapshot serialized directly to Desktop Diagnostics UI & logs.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AudioMetricsSnapshot {
    pub engine_state: EngineState,
    /// Measured control RTT / 2 in milliseconds (0.0 when no ping has completed yet).
    pub latency_ms: f32,
    /// Measured RFC 3550 interarrival jitter in milliseconds.
    pub jitter_ms: f32,
    /// Measured packet loss ratio in percent (0.0..=100.0).
    pub packet_loss_percent: f32,
    /// Actual measured audio payload bitrate in bits per second.
    pub current_bitrate_bps: u32,
    /// Current adaptive jitter buffer target depth in milliseconds.
    pub buffer_size_ms: u32,
    /// Total playback buffer underruns observed in this session.
    pub audio_underruns: u64,
    /// Total audio clipping events observed.
    pub clipping_events: u64,
    /// Total packets sent / received.
    pub packets_sent: u64,
    pub packets_received: u64,
    pub packets_lost: u64,
    pub packets_late_dropped: u64,
    pub plc_frames_generated: u64,
    /// Real instantaneous RMS audio level in 0.0..=1.0 for UI activity meter.
    pub input_level_rms: f32,
    pub output_level_rms: f32,
    /// Elapsed session uptime in seconds.
    pub uptime_secs: u64,
}

/// Lock-free atomic metrics collector updated directly by real audio & transport threads.
pub struct AudioMetrics {
    started_at: parking_lot::RwLock<Option<Instant>>,
    state: parking_lot::RwLock<EngineState>,
    latency_us: AtomicU64,
    jitter_us: AtomicU64,
    current_bitrate_bps: AtomicU32,
    buffer_size_ms: AtomicU32,
    audio_underruns: AtomicU64,
    clipping_events: AtomicU64,
    packets_sent: AtomicU64,
    packets_received: AtomicU64,
    packets_lost: AtomicU64,
    packets_late_dropped: AtomicU64,
    plc_frames: AtomicU64,
    /// Fixed-point 0..=10000 for 0.0..=1.0 RMS
    input_rms_e4: AtomicI32,
    output_rms_e4: AtomicI32,
}

impl Default for AudioMetrics {
    fn default() -> Self {
        Self::new()
    }
}

impl AudioMetrics {
    pub fn new() -> Self {
        Self {
            started_at: parking_lot::RwLock::new(None),
            state: parking_lot::RwLock::new(EngineState::Idle),
            latency_us: AtomicU64::new(0),
            jitter_us: AtomicU64::new(0),
            current_bitrate_bps: AtomicU32::new(0),
            buffer_size_ms: AtomicU32::new(0),
            audio_underruns: AtomicU64::new(0),
            clipping_events: AtomicU64::new(0),
            packets_sent: AtomicU64::new(0),
            packets_received: AtomicU64::new(0),
            packets_lost: AtomicU64::new(0),
            packets_late_dropped: AtomicU64::new(0),
            plc_frames: AtomicU64::new(0),
            input_rms_e4: AtomicI32::new(0),
            output_rms_e4: AtomicI32::new(0),
        }
    }

    pub fn reset_for_new_session(&self) {
        *self.started_at.write() = Some(Instant::now());
        self.latency_us.store(0, Ordering::Relaxed);
        self.jitter_us.store(0, Ordering::Relaxed);
        self.current_bitrate_bps.store(0, Ordering::Relaxed);
        self.audio_underruns.store(0, Ordering::Relaxed);
        self.clipping_events.store(0, Ordering::Relaxed);
        self.packets_sent.store(0, Ordering::Relaxed);
        self.packets_received.store(0, Ordering::Relaxed);
        self.packets_lost.store(0, Ordering::Relaxed);
        self.packets_late_dropped.store(0, Ordering::Relaxed);
        self.plc_frames.store(0, Ordering::Relaxed);
        self.input_rms_e4.store(0, Ordering::Relaxed);
        self.output_rms_e4.store(0, Ordering::Relaxed);
    }

    pub fn set_state(&self, state: EngineState) {
        *self.state.write() = state;
        if state == EngineState::Idle {
            *self.started_at.write() = None;
            self.input_rms_e4.store(0, Ordering::Relaxed);
            self.output_rms_e4.store(0, Ordering::Relaxed);
        }
    }

    pub fn record_rtt_us(&self, rtt_us: u64) {
        // Estimated one-way network latency = RTT / 2
        self.latency_us.store(rtt_us / 2, Ordering::Relaxed);
    }

    pub fn record_jitter_us(&self, jitter_us: u64) {
        self.jitter_us.store(jitter_us, Ordering::Relaxed);
    }

    pub fn record_bitrate_bps(&self, bps: u32) {
        self.current_bitrate_bps.store(bps, Ordering::Relaxed);
    }

    pub fn record_buffer_ms(&self, ms: u32) {
        self.buffer_size_ms.store(ms, Ordering::Relaxed);
    }

    pub fn inc_underrun(&self) {
        self.audio_underruns.fetch_add(1, Ordering::Relaxed);
    }

    pub fn inc_clipping(&self) {
        self.clipping_events.fetch_add(1, Ordering::Relaxed);
    }

    pub fn inc_packets_sent(&self) {
        self.packets_sent.fetch_add(1, Ordering::Relaxed);
    }

    pub fn inc_packets_received(&self) {
        self.packets_received.fetch_add(1, Ordering::Relaxed);
    }

    pub fn add_packets_lost(&self, n: u64) {
        self.packets_lost.fetch_add(n, Ordering::Relaxed);
    }

    pub fn inc_late_dropped(&self) {
        self.packets_late_dropped.fetch_add(1, Ordering::Relaxed);
    }

    pub fn inc_plc_frame(&self) {
        self.plc_frames.fetch_add(1, Ordering::Relaxed);
    }

    pub fn set_input_rms(&self, rms: f32) {
        let clamped = (rms.clamp(0.0, 1.0) * 10_000.0) as i32;
        self.input_rms_e4.store(clamped, Ordering::Relaxed);
    }

    pub fn set_output_rms(&self, rms: f32) {
        let clamped = (rms.clamp(0.0, 1.0) * 10_000.0) as i32;
        self.output_rms_e4.store(clamped, Ordering::Relaxed);
    }

    pub fn snapshot(&self) -> AudioMetricsSnapshot {
        let rx = self.packets_received.load(Ordering::Relaxed);
        let lost = self.packets_lost.load(Ordering::Relaxed);
        let total = rx + lost;
        let loss_pct = if total > 0 {
            (lost as f32 / total as f32) * 100.0
        } else {
            0.0
        };
        let uptime_secs = self
            .started_at
            .read()
            .map(|t| t.elapsed().as_secs())
            .unwrap_or(0);

        AudioMetricsSnapshot {
            engine_state: *self.state.read(),
            latency_ms: self.latency_us.load(Ordering::Relaxed) as f32 / 1000.0,
            jitter_ms: self.jitter_us.load(Ordering::Relaxed) as f32 / 1000.0,
            packet_loss_percent: loss_pct,
            current_bitrate_bps: self.current_bitrate_bps.load(Ordering::Relaxed),
            buffer_size_ms: self.buffer_size_ms.load(Ordering::Relaxed),
            audio_underruns: self.audio_underruns.load(Ordering::Relaxed),
            clipping_events: self.clipping_events.load(Ordering::Relaxed),
            packets_sent: self.packets_sent.load(Ordering::Relaxed),
            packets_received: rx,
            packets_lost: lost,
            packets_late_dropped: self.packets_late_dropped.load(Ordering::Relaxed),
            plc_frames_generated: self.plc_frames.load(Ordering::Relaxed),
            input_level_rms: self.input_rms_e4.load(Ordering::Relaxed) as f32 / 10_000.0,
            output_level_rms: self.output_rms_e4.load(Ordering::Relaxed) as f32 / 10_000.0,
            uptime_secs,
        }
    }
}
