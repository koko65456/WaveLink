//! Adaptive Jitter Buffer:
//! - Sequence reordering (`BTreeMap`)
//! - Missing packet detection -> signals Opus PLC / FEC recovery
//! - Late packet dropping
//! - RFC 3550 interarrival jitter estimation
//! - Dynamic target buffer depth adaptation within preset bounds
//! - Underrun detection and post-interruption recovery.

use std::collections::BTreeMap;
use std::time::Instant;
use wavelink_protocol::LatencyPreset;

#[derive(Debug, Clone)]
pub struct BufferedPacket {
    pub sequence: u64,
    pub timestamp_us: u64,
    pub opus_payload: Vec<u8>,
    pub discontinuity: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JitterPopResult {
    /// Normal in-order packet ready for Opus decoding.
    Packet(Vec<u8>),
    /// Packet is missing, but the next packet is present so Opus in-band FEC can recover it.
    RecoverWithFec { next_packet: Vec<u8> },
    /// Packet is missing (network loss) -> caller should run Opus PLC.
    MissingPacketPlc,
    /// Buffer is still pre-filling / recovering from an underrun -> output silence or PLC.
    BufferingUnderrun,
}

#[derive(Debug, Clone, Default)]
pub struct JitterBufferStats {
    pub current_target_ms: u32,
    pub queued_frames: usize,
    pub jitter_us: u64,
    pub late_dropped: u64,
    pub lost_packets: u64,
    pub underruns: u64,
}

/// Sequence-ordered adaptive jitter buffer for real-time Opus audio playback.
pub struct AdaptiveJitterBuffer {
    frame_duration_ms: u16,
    min_ms: u16,
    max_ms: u16,
    target_ms: u16,
    queue: BTreeMap<u64, BufferedPacket>,
    next_playout_seq: Option<u64>,
    priming: bool,
    // RFC 3550 jitter estimation state
    last_arrival: Option<Instant>,
    last_sender_ts_us: Option<u64>,
    jitter_us_estimate: f64,
    consecutive_clean_pops: u32,
    // Diagnostic counters
    late_dropped: u64,
    lost_packets: u64,
    underruns: u64,
}

impl AdaptiveJitterBuffer {
    pub fn new(frame_duration_ms: u16, preset: LatencyPreset, custom_buffer_ms: Option<u16>) -> Self {
        let (min_ms, target_ms, max_ms) = preset.buffer_bounds_ms(custom_buffer_ms);
        Self {
            frame_duration_ms: frame_duration_ms.max(10),
            min_ms,
            max_ms,
            target_ms,
            queue: BTreeMap::new(),
            next_playout_seq: None,
            priming: true,
            last_arrival: None,
            last_sender_ts_us: None,
            jitter_us_estimate: 0.0,
            consecutive_clean_pops: 0,
            late_dropped: 0,
            lost_packets: 0,
            underruns: 0,
        }
    }

    pub fn update_preset(&mut self, preset: LatencyPreset, custom_buffer_ms: Option<u16>) {
        let (min_ms, target_ms, max_ms) = preset.buffer_bounds_ms(custom_buffer_ms);
        self.min_ms = min_ms;
        self.max_ms = max_ms;
        self.target_ms = target_ms.clamp(min_ms, max_ms);
    }

    pub fn reset(&mut self) {
        self.queue.clear();
        self.next_playout_seq = None;
        self.priming = true;
        self.last_arrival = None;
        self.last_sender_ts_us = None;
        self.consecutive_clean_pops = 0;
    }

    /// Inserts a newly arrived authenticated audio packet into the ordered buffer.
    /// Returns `false` if the packet arrived too late and was dropped.
    pub fn push(&mut self, packet: BufferedPacket, arrival_time: Instant) -> bool {
        if packet.discontinuity {
            self.reset();
        }

        // Update RFC 3550 interarrival jitter estimate: J = J + (|D| - J) / 16
        if let (Some(prev_arr), Some(prev_ts)) = (self.last_arrival, self.last_sender_ts_us) {
            let arrival_delta_us = arrival_time.saturating_duration_since(prev_arr).as_micros() as i64;
            let sender_delta_us = packet.timestamp_us.wrapping_sub(prev_ts) as i64;
            let transit_diff = (arrival_delta_us - sender_delta_us).unsigned_abs() as f64;
            self.jitter_us_estimate += (transit_diff - self.jitter_us_estimate) / 16.0;
        }
        self.last_arrival = Some(arrival_time);
        self.last_sender_ts_us = Some(packet.timestamp_us);

        // Adapt target buffer depth smoothly upward if jitter spikes
        let desired_from_jitter = ((self.jitter_us_estimate / 1000.0) * 3.0).ceil() as u16;
        if desired_from_jitter > self.target_ms {
            self.target_ms = desired_from_jitter.min(self.max_ms);
            self.consecutive_clean_pops = 0;
        }

        // Drop packets older than current playout cursor
        if let Some(next_seq) = self.next_playout_seq {
            if packet.sequence < next_seq {
                self.late_dropped += 1;
                return false;
            }
        }

        self.queue.insert(packet.sequence, packet);

        // Guard against runaway queue buildup (drop oldest overflow frames to cap latency)
        let max_frames = ((self.max_ms as usize) / (self.frame_duration_ms as usize)).max(4) + 2;
        while self.queue.len() > max_frames {
            if let Some((&oldest_seq, _)) = self.queue.iter().next() {
                self.queue.remove(&oldest_seq);
                if let Some(cursor) = self.next_playout_seq {
                    if oldest_seq >= cursor {
                        self.next_playout_seq = Some(oldest_seq + 1);
                    }
                }
            }
        }
        true
    }

    /// Pops the next audio frame at playout cadence (every `frame_duration_ms`).
    pub fn pop(&mut self) -> JitterPopResult {
        let target_frames = ((self.target_ms as usize) / (self.frame_duration_ms as usize)).max(1);

        if self.priming {
            if self.queue.len() < target_frames {
                return JitterPopResult::BufferingUnderrun;
            }
            self.priming = false;
            if self.next_playout_seq.is_none() {
                self.next_playout_seq = self.queue.keys().next().copied();
            }
        }

        let Some(seq) = self.next_playout_seq else {
            self.priming = true;
            self.underruns += 1;
            return JitterPopResult::BufferingUnderrun;
        };

        if let Some(pkt) = self.queue.remove(&seq) {
            self.next_playout_seq = Some(seq + 1);
            self.consecutive_clean_pops = self.consecutive_clean_pops.saturating_add(1);
            // Gradually relax buffer back toward min_ms after sustained clean playback (~5s)
            if self.consecutive_clean_pops >= 250 && self.target_ms > self.min_ms {
                let jitter_floor = (((self.jitter_us_estimate / 1000.0) * 2.5).ceil() as u16)
                    .max(self.min_ms);
                if self.target_ms > jitter_floor {
                    self.target_ms = self.target_ms.saturating_sub(self.frame_duration_ms).max(jitter_floor);
                }
                self.consecutive_clean_pops = 0;
            }
            return JitterPopResult::Packet(pkt.opus_payload);
        }

        // Current sequence missing — check if future packets exist (packet loss) vs total underrun
        if self.queue.is_empty() {
            self.underruns += 1;
            self.priming = true;
            self.consecutive_clean_pops = 0;
            // Expand buffer by one frame step to absorb instability
            self.target_ms = (self.target_ms + self.frame_duration_ms).min(self.max_ms);
            return JitterPopResult::BufferingUnderrun;
        }

        // Advance cursor past missing packet; use in-band FEC if `seq + 1` is already buffered
        self.lost_packets += 1;
        self.next_playout_seq = Some(seq + 1);
        self.consecutive_clean_pops = 0;

        if let Some(next_pkt) = self.queue.get(&(seq + 1)) {
            JitterPopResult::RecoverWithFec {
                next_packet: next_pkt.opus_payload.clone(),
            }
        } else {
            JitterPopResult::MissingPacketPlc
        }
    }

    pub fn stats(&self) -> JitterBufferStats {
        JitterBufferStats {
            current_target_ms: self.target_ms as u32,
            queued_frames: self.queue.len(),
            jitter_us: self.jitter_us_estimate as u64,
            late_dropped: self.late_dropped,
            lost_packets: self.lost_packets,
            underruns: self.underruns,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn reorders_out_of_order_packets_handles_loss_fec_late_drop_and_underrun() {
        let mut jb = AdaptiveJitterBuffer::new(20, LatencyPreset::Balanced, None);
        let t0 = Instant::now();

        // Push packets 1, 3, 2 (out of order) -> target_ms=40ms (2 frames)
        assert!(jb.push(
            BufferedPacket {
                sequence: 1,
                timestamp_us: 20_000,
                opus_payload: vec![1],
                discontinuity: false,
            },
            t0
        ));
        // Still priming (only 1 frame)
        assert_eq!(jb.pop(), JitterPopResult::BufferingUnderrun);

        assert!(jb.push(
            BufferedPacket {
                sequence: 3,
                timestamp_us: 60_000,
                opus_payload: vec![3],
                discontinuity: false,
            },
            t0 + Duration::from_millis(20)
        ));
        assert!(jb.push(
            BufferedPacket {
                sequence: 2,
                timestamp_us: 40_000,
                opus_payload: vec![2],
                discontinuity: false,
            },
            t0 + Duration::from_millis(25)
        ));

        // Pops strictly in order: 1, 2, 3!
        assert_eq!(jb.pop(), JitterPopResult::Packet(vec![1]));
        assert_eq!(jb.pop(), JitterPopResult::Packet(vec![2]));
        assert_eq!(jb.pop(), JitterPopResult::Packet(vec![3]));

        // Late duplicate/old packet 1 must be dropped
        assert!(!jb.push(
            BufferedPacket {
                sequence: 1,
                timestamp_us: 20_000,
                opus_payload: vec![1],
                discontinuity: false,
            },
            t0 + Duration::from_millis(60)
        ));
        assert_eq!(jb.stats().late_dropped, 1);

        // Skip seq 4, deliver seq 5 -> triggers FEC recovery using packet 5, then plays packet 5
        assert!(jb.push(
            BufferedPacket {
                sequence: 5,
                timestamp_us: 100_000,
                opus_payload: vec![5],
                discontinuity: false,
            },
            t0 + Duration::from_millis(80)
        ));
        assert_eq!(
            jb.pop(),
            JitterPopResult::RecoverWithFec {
                next_packet: vec![5]
            }
        );
        assert_eq!(jb.pop(), JitterPopResult::Packet(vec![5]));
        assert_eq!(jb.stats().lost_packets, 1);

        // Next pop on empty queue triggers underrun & adaptive target expansion
        assert_eq!(jb.pop(), JitterPopResult::BufferingUnderrun);
        assert_eq!(jb.stats().underruns, 1);
        assert!(jb.stats().current_target_ms >= 60);
    }
}
