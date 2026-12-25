//! Authenticated, ChaCha20-Poly1305 encrypted UDP audio packet transport with per-stream replay protection.

use crate::error::{NetworkError, Result};
use crate::security::crypto::{decrypt_audio_packet, encrypt_audio_packet, ReplayWindow};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::net::UdpSocket;
use wavelink_protocol::{
    AudioPacketHeader, AudioStreamId, AEAD_TAG_LEN, AUDIO_HEADER_LEN, MAX_AUDIO_PAYLOAD_LEN,
    PROTOCOL_VERSION,
};

/// Decrypted incoming audio frame delivered to the audio decoder & jitter buffer.
#[derive(Debug, Clone)]
pub struct ReceivedAudioPacket {
    pub stream_id: AudioStreamId,
    pub flags: u8,
    pub sequence: u32,
    pub extended_sequence: u64,
    pub timestamp_us: u64,
    pub opus_payload: Vec<u8>,
}

/// Real-time transport counters (zero fake data).
#[derive(Debug, Clone, Default)]
pub struct TransportStatsSnapshot {
    pub packets_sent: u64,
    pub bytes_sent: u64,
    pub packets_received: u64,
    pub bytes_received: u64,
    pub packets_rejected_auth: u64,
    pub packets_rejected_replay: u64,
    pub packets_rejected_malformed: u64,
}

/// Session-bound encrypted UDP audio transport.
pub struct UdpAudioTransport {
    socket: UdpSocket,
    session_token: u64,
    send_key: [u8; 32],
    recv_key: [u8; 32],
    send_sequences: Mutex<HashMap<AudioStreamId, u64>>,
    replay_windows: Mutex<HashMap<AudioStreamId, ReplayWindow>>,
    packets_sent: AtomicU64,
    bytes_sent: AtomicU64,
    packets_received: AtomicU64,
    bytes_received: AtomicU64,
    packets_rejected_auth: AtomicU64,
    packets_rejected_replay: AtomicU64,
    packets_rejected_malformed: AtomicU64,
}

impl UdpAudioTransport {
    /// Binds an ephemeral local UDP socket for an authenticated session.
    pub async fn bind(
        bind_addr: &str,
        session_id: &[u8; 16],
        send_key: [u8; 32],
        recv_key: [u8; 32],
    ) -> Result<Self> {
        let socket = UdpSocket::bind(bind_addr).await?;
        Ok(Self {
            socket,
            session_token: AudioPacketHeader::session_token_from_id(session_id),
            send_key,
            recv_key,
            send_sequences: Mutex::new(HashMap::new()),
            replay_windows: Mutex::new(HashMap::new()),
            packets_sent: AtomicU64::new(0),
            bytes_sent: AtomicU64::new(0),
            packets_received: AtomicU64::new(0),
            bytes_received: AtomicU64::new(0),
            packets_rejected_auth: AtomicU64::new(0),
            packets_rejected_replay: AtomicU64::new(0),
            packets_rejected_malformed: AtomicU64::new(0),
        })
    }

    pub fn local_port(&self) -> Result<u16> {
        Ok(self.socket.local_addr()?.port())
    }

    pub async fn connect_remote(&self, peer_addr: SocketAddr) -> Result<()> {
        self.socket.connect(peer_addr).await?;
        Ok(())
    }

    /// Encrypts and transmits one Opus audio packet to `dest`.
    pub async fn send_audio_to(
        &self,
        dest: SocketAddr,
        stream_id: AudioStreamId,
        flags: u8,
        timestamp_us: u64,
        opus_payload: &[u8],
    ) -> Result<u32> {
        if opus_payload.len() > MAX_AUDIO_PAYLOAD_LEN {
            return Err(NetworkError::Protocol(
                wavelink_protocol::ProtocolError::PayloadTooLarge {
                    actual: opus_payload.len(),
                    max: MAX_AUDIO_PAYLOAD_LEN,
                },
            ));
        }

        let extended_seq = {
            let mut seqs = self.send_sequences.lock();
            let entry = seqs.entry(stream_id).or_insert(0);
            *entry = entry.wrapping_add(1);
            *entry
        };
        let wire_seq = extended_seq as u32;

        let header = AudioPacketHeader {
            version: PROTOCOL_VERSION,
            stream_id,
            flags,
            payload_len: opus_payload.len() as u16,
            session_token: self.session_token,
            sequence: wire_seq,
            timestamp_us,
        };
        let datagram = encrypt_audio_packet(&self.send_key, &header, extended_seq, opus_payload)?;
        let written = self.socket.send_to(&datagram, dest).await?;
        self.packets_sent.fetch_add(1, Ordering::Relaxed);
        self.bytes_sent.fetch_add(written as u64, Ordering::Relaxed);
        Ok(wire_seq)
    }

    /// Receives and authenticates the next valid UDP audio packet, silently dropping
    /// malformed, wrong-session, replayed, or unauthenticated packets while updating counters.
    pub async fn recv_audio(&self) -> Result<(ReceivedAudioPacket, SocketAddr)> {
        let mut buf = vec![0u8; AUDIO_HEADER_LEN + MAX_AUDIO_PAYLOAD_LEN + AEAD_TAG_LEN + 64];
        loop {
            let (len, src) = self.socket.recv_from(&mut buf).await?;
            let datagram = &buf[..len];

            let header = match AudioPacketHeader::from_bytes(datagram) {
                Ok(h) => h,
                Err(_) => {
                    self.packets_rejected_malformed
                        .fetch_add(1, Ordering::Relaxed);
                    continue;
                }
            };

            if header.session_token != self.session_token {
                self.packets_rejected_auth.fetch_add(1, Ordering::Relaxed);
                continue;
            }

            // 1. Check replay window without mutating state yet
            let extended_seq = {
                let windows = self.replay_windows.lock();
                if let Some(win) = windows.get(&header.stream_id) {
                    let ext = win.expand_seq(header.sequence);
                    if win.check(ext).is_err() {
                        self.packets_rejected_replay.fetch_add(1, Ordering::Relaxed);
                        continue;
                    }
                    ext
                } else {
                    header.sequence as u64
                }
            };

            // 2. Decrypt & verify ChaCha20-Poly1305 AEAD tag
            let opus_payload =
                match decrypt_audio_packet(&self.recv_key, datagram, &header, extended_seq) {
                    Ok(pt) => pt,
                    Err(_) => {
                        self.packets_rejected_auth.fetch_add(1, Ordering::Relaxed);
                        continue;
                    }
                };

            // 3. Commit sequence to anti-replay window only AFTER AEAD passes
            {
                let mut windows = self.replay_windows.lock();
                windows
                    .entry(header.stream_id)
                    .or_default()
                    .mark_accepted(extended_seq);
            }

            self.packets_received.fetch_add(1, Ordering::Relaxed);
            self.bytes_received.fetch_add(len as u64, Ordering::Relaxed);

            return Ok((
                ReceivedAudioPacket {
                    stream_id: header.stream_id,
                    flags: header.flags,
                    sequence: header.sequence,
                    extended_sequence: extended_seq,
                    timestamp_us: header.timestamp_us,
                    opus_payload,
                },
                src,
            ));
        }
    }

    pub fn stats(&self) -> TransportStatsSnapshot {
        TransportStatsSnapshot {
            packets_sent: self.packets_sent.load(Ordering::Relaxed),
            bytes_sent: self.bytes_sent.load(Ordering::Relaxed),
            packets_received: self.packets_received.load(Ordering::Relaxed),
            bytes_received: self.bytes_received.load(Ordering::Relaxed),
            packets_rejected_auth: self.packets_rejected_auth.load(Ordering::Relaxed),
            packets_rejected_replay: self.packets_rejected_replay.load(Ordering::Relaxed),
            packets_rejected_malformed: self.packets_rejected_malformed.load(Ordering::Relaxed),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn encrypted_udp_audio_roundtrip_and_replay_rejection() {
        let session_id = [0x42u8; 16];
        let s2c_key = [0x11u8; 32];
        let c2s_key = [0x22u8; 32];

        let server = UdpAudioTransport::bind("127.0.0.1:0", &session_id, s2c_key, c2s_key)
            .await
            .unwrap();
        let client = UdpAudioTransport::bind("127.0.0.1:0", &session_id, c2s_key, s2c_key)
            .await
            .unwrap();

        let client_addr: SocketAddr = format!("127.0.0.1:{}", client.local_port().unwrap())
            .parse()
            .unwrap();

        // Send a valid encrypted packet
        let payload = vec![0xFC, 0x01, 0x02, 0x03, 0x04, 0x05];
        let seq = server
            .send_audio_to(
                client_addr,
                AudioStreamId::DesktopSystemToAndroid,
                0,
                40_000,
                &payload,
            )
            .await
            .unwrap();
        assert_eq!(seq, 1);

        let (pkt, _) = client.recv_audio().await.unwrap();
        assert_eq!(pkt.sequence, 1);
        assert_eq!(pkt.opus_payload, payload);

        // Inject a replayed copy of packet 1 AND a malformed packet, followed by valid packet 2
        let replay_hdr = AudioPacketHeader {
            version: PROTOCOL_VERSION,
            stream_id: AudioStreamId::DesktopSystemToAndroid,
            flags: 0,
            payload_len: payload.len() as u16,
            session_token: AudioPacketHeader::session_token_from_id(&session_id),
            sequence: 1,
            timestamp_us: 40_000,
        };
        let replay_datagram = encrypt_audio_packet(&s2c_key, &replay_hdr, 1, &payload).unwrap();
        let raw_sock = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        raw_sock.send_to(b"GARBAGE", client_addr).await.unwrap();
        raw_sock.send_to(&replay_datagram, client_addr).await.unwrap();

        let payload2 = vec![0xFC, 0x09, 0x08];
        server
            .send_audio_to(
                client_addr,
                AudioStreamId::DesktopSystemToAndroid,
                0,
                60_000,
                &payload2,
            )
            .await
            .unwrap();

        let (pkt2, _) = client.recv_audio().await.unwrap();
        assert_eq!(pkt2.sequence, 2);
        assert_eq!(pkt2.opus_payload, payload2);

        let stats = client.stats();
        assert_eq!(stats.packets_received, 2);
        assert_eq!(stats.packets_rejected_malformed, 1);
        assert_eq!(stats.packets_rejected_replay, 1);
    }
}
