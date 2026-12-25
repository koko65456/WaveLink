//! Strict big-endian binary framing for Discovery UDP, TCP Control, and UDP Audio packets.

use crate::constants::{
    AEAD_TAG_LEN, AUDIO_HEADER_LEN, AUDIO_MAGIC, CONTROL_HEADER_LEN, CONTROL_MAGIC,
    DISCOVERY_HEADER_LEN, FLAG_ENCRYPTED, MAX_AUDIO_PAYLOAD_LEN, MAX_CONTROL_PAYLOAD_LEN,
    MAX_DISCOVERY_PAYLOAD_LEN, PROTOCOL_VERSION,
};
use crate::error::{ProtocolError, Result};
use crate::types::{AudioStreamId, MessageType};

/// 16-byte big-endian binary header for UDP fallback discovery packets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiscoveryHeader {
    pub version: u8,
    pub msg_type: MessageType,
    pub flags: u16,
    pub sequence: u32,
    pub payload_len: u32,
}

impl DiscoveryHeader {
    pub fn to_bytes(&self) -> [u8; DISCOVERY_HEADER_LEN] {
        let mut out = [0u8; DISCOVERY_HEADER_LEN];
        out[0..4].copy_from_slice(&CONTROL_MAGIC);
        out[4] = self.version;
        out[5] = self.msg_type as u8;
        out[6..8].copy_from_slice(&self.flags.to_be_bytes());
        out[8..12].copy_from_slice(&self.sequence.to_be_bytes());
        out[12..16].copy_from_slice(&self.payload_len.to_be_bytes());
        out
    }

    pub fn from_bytes(buf: &[u8]) -> Result<Self> {
        if buf.len() < DISCOVERY_HEADER_LEN {
            return Err(ProtocolError::TruncatedFrame {
                expected: DISCOVERY_HEADER_LEN,
                actual: buf.len(),
            });
        }
        let magic: [u8; 4] = buf[0..4].try_into().unwrap();
        if magic != CONTROL_MAGIC {
            return Err(ProtocolError::InvalidMagic {
                expected: CONTROL_MAGIC,
                actual: magic,
            });
        }
        let version = buf[4];
        if version != PROTOCOL_VERSION {
            return Err(ProtocolError::UnsupportedVersion(version));
        }
        let msg_type = MessageType::from_u8(buf[5])?;
        if !matches!(
            msg_type,
            MessageType::Discover | MessageType::DiscoverResponse
        ) {
            return Err(ProtocolError::UnknownMessageType(buf[5]));
        }
        let flags = u16::from_be_bytes(buf[6..8].try_into().unwrap());
        let sequence = u32::from_be_bytes(buf[8..12].try_into().unwrap());
        let payload_len = u32::from_be_bytes(buf[12..16].try_into().unwrap());
        if payload_len as usize > MAX_DISCOVERY_PAYLOAD_LEN {
            return Err(ProtocolError::PayloadTooLarge {
                actual: payload_len as usize,
                max: MAX_DISCOVERY_PAYLOAD_LEN,
            });
        }
        Ok(Self {
            version,
            msg_type,
            flags,
            sequence,
            payload_len,
        })
    }
}

/// Complete UDP discovery packet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveryFrame {
    pub header: DiscoveryHeader,
    pub payload: Vec<u8>,
}

impl DiscoveryFrame {
    pub fn new(msg_type: MessageType, sequence: u32, payload: Vec<u8>) -> Result<Self> {
        if !matches!(
            msg_type,
            MessageType::Discover | MessageType::DiscoverResponse
        ) {
            return Err(ProtocolError::UnknownMessageType(msg_type as u8));
        }
        if payload.len() > MAX_DISCOVERY_PAYLOAD_LEN {
            return Err(ProtocolError::PayloadTooLarge {
                actual: payload.len(),
                max: MAX_DISCOVERY_PAYLOAD_LEN,
            });
        }
        Ok(Self {
            header: DiscoveryHeader {
                version: PROTOCOL_VERSION,
                msg_type,
                flags: 0,
                sequence,
                payload_len: payload.len() as u32,
            },
            payload,
        })
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(DISCOVERY_HEADER_LEN + self.payload.len());
        out.extend_from_slice(&self.header.to_bytes());
        out.extend_from_slice(&self.payload);
        out
    }

    pub fn decode(datagram: &[u8]) -> Result<Self> {
        let header = DiscoveryHeader::from_bytes(datagram)?;
        let expected_total = DISCOVERY_HEADER_LEN + header.payload_len as usize;
        if datagram.len() != expected_total {
            return Err(ProtocolError::LengthMismatch {
                declared: expected_total,
                actual: datagram.len(),
            });
        }
        Ok(Self {
            header,
            payload: datagram[DISCOVERY_HEADER_LEN..].to_vec(),
        })
    }
}

/// 36-byte big-endian binary header for TCP control frames.
/// Also used verbatim as AEAD AAD when `FLAG_ENCRYPTED` is set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ControlHeader {
    pub version: u8,
    pub msg_type: MessageType,
    pub flags: u16,
    pub session_id: [u8; 16],
    pub sequence: u64,
    pub payload_len: u32,
}

impl ControlHeader {
    pub fn is_encrypted(&self) -> bool {
        (self.flags & FLAG_ENCRYPTED) != 0
    }

    pub fn to_bytes(&self) -> [u8; CONTROL_HEADER_LEN] {
        let mut out = [0u8; CONTROL_HEADER_LEN];
        out[0..4].copy_from_slice(&CONTROL_MAGIC);
        out[4] = self.version;
        out[5] = self.msg_type as u8;
        out[6..8].copy_from_slice(&self.flags.to_be_bytes());
        out[8..24].copy_from_slice(&self.session_id);
        out[24..32].copy_from_slice(&self.sequence.to_be_bytes());
        out[32..36].copy_from_slice(&self.payload_len.to_be_bytes());
        out
    }

    pub fn from_bytes(buf: &[u8]) -> Result<Self> {
        if buf.len() < CONTROL_HEADER_LEN {
            return Err(ProtocolError::TruncatedFrame {
                expected: CONTROL_HEADER_LEN,
                actual: buf.len(),
            });
        }
        let magic: [u8; 4] = buf[0..4].try_into().unwrap();
        if magic != CONTROL_MAGIC {
            return Err(ProtocolError::InvalidMagic {
                expected: CONTROL_MAGIC,
                actual: magic,
            });
        }
        let version = buf[4];
        if version != PROTOCOL_VERSION {
            return Err(ProtocolError::UnsupportedVersion(version));
        }
        let msg_type = MessageType::from_u8(buf[5])?;
        let flags = u16::from_be_bytes(buf[6..8].try_into().unwrap());
        let mut session_id = [0u8; 16];
        session_id.copy_from_slice(&buf[8..24]);
        let sequence = u64::from_be_bytes(buf[24..32].try_into().unwrap());
        let payload_len = u32::from_be_bytes(buf[32..36].try_into().unwrap());
        if payload_len as usize > MAX_CONTROL_PAYLOAD_LEN {
            return Err(ProtocolError::PayloadTooLarge {
                actual: payload_len as usize,
                max: MAX_CONTROL_PAYLOAD_LEN,
            });
        }
        Ok(Self {
            version,
            msg_type,
            flags,
            session_id,
            sequence,
            payload_len,
        })
    }
}

/// Complete TCP control frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ControlFrame {
    pub header: ControlHeader,
    pub payload: Vec<u8>,
}

impl ControlFrame {
    pub fn new(
        msg_type: MessageType,
        flags: u16,
        session_id: [u8; 16],
        sequence: u64,
        payload: Vec<u8>,
    ) -> Result<Self> {
        if payload.len() > MAX_CONTROL_PAYLOAD_LEN {
            return Err(ProtocolError::PayloadTooLarge {
                actual: payload.len(),
                max: MAX_CONTROL_PAYLOAD_LEN,
            });
        }
        Ok(Self {
            header: ControlHeader {
                version: PROTOCOL_VERSION,
                msg_type,
                flags,
                session_id,
                sequence,
                payload_len: payload.len() as u32,
            },
            payload,
        })
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(CONTROL_HEADER_LEN + self.payload.len());
        out.extend_from_slice(&self.header.to_bytes());
        out.extend_from_slice(&self.payload);
        out
    }

    pub fn decode(bytes: &[u8]) -> Result<Self> {
        let header = ControlHeader::from_bytes(bytes)?;
        let expected_total = CONTROL_HEADER_LEN + header.payload_len as usize;
        if bytes.len() != expected_total {
            return Err(ProtocolError::LengthMismatch {
                declared: expected_total,
                actual: bytes.len(),
            });
        }
        Ok(Self {
            header,
            payload: bytes[CONTROL_HEADER_LEN..].to_vec(),
        })
    }
}

/// 28-byte big-endian UDP audio packet header (authenticated verbatim as AEAD AAD).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioPacketHeader {
    pub version: u8,
    pub stream_id: AudioStreamId,
    pub flags: u8,
    pub payload_len: u16,
    pub session_token: u64,
    pub sequence: u32,
    pub timestamp_us: u64,
}

impl AudioPacketHeader {
    /// Packs `stream_id` (bits 0..1) and upper flag bits (bits 2..7) into the single stream_flags byte.
    pub fn stream_flags_byte(&self) -> u8 {
        (self.stream_id as u8 & 0x03) | (self.flags & 0xFC)
    }

    pub fn to_bytes(&self) -> [u8; AUDIO_HEADER_LEN] {
        let mut out = [0u8; AUDIO_HEADER_LEN];
        out[0..4].copy_from_slice(&AUDIO_MAGIC);
        out[4] = self.version;
        out[5] = self.stream_flags_byte();
        out[6..8].copy_from_slice(&self.payload_len.to_be_bytes());
        out[8..16].copy_from_slice(&self.session_token.to_be_bytes());
        out[16..20].copy_from_slice(&self.sequence.to_be_bytes());
        out[20..28].copy_from_slice(&self.timestamp_us.to_be_bytes());
        out
    }

    pub fn from_bytes(buf: &[u8]) -> Result<Self> {
        if buf.len() < AUDIO_HEADER_LEN + AEAD_TAG_LEN {
            return Err(ProtocolError::TruncatedFrame {
                expected: AUDIO_HEADER_LEN + AEAD_TAG_LEN,
                actual: buf.len(),
            });
        }
        let magic: [u8; 4] = buf[0..4].try_into().unwrap();
        if magic != AUDIO_MAGIC {
            return Err(ProtocolError::InvalidMagic {
                expected: AUDIO_MAGIC,
                actual: magic,
            });
        }
        let version = buf[4];
        if version != PROTOCOL_VERSION {
            return Err(ProtocolError::UnsupportedVersion(version));
        }
        let stream_flags = buf[5];
        let stream_id = AudioStreamId::from_u8(stream_flags)?;
        let flags = stream_flags & 0xFC;
        let payload_len = u16::from_be_bytes(buf[6..8].try_into().unwrap());
        if payload_len as usize > MAX_AUDIO_PAYLOAD_LEN {
            return Err(ProtocolError::PayloadTooLarge {
                actual: payload_len as usize,
                max: MAX_AUDIO_PAYLOAD_LEN,
            });
        }
        let expected_total = AUDIO_HEADER_LEN + payload_len as usize + AEAD_TAG_LEN;
        if buf.len() != expected_total {
            return Err(ProtocolError::LengthMismatch {
                declared: expected_total,
                actual: buf.len(),
            });
        }
        let session_token = u64::from_be_bytes(buf[8..16].try_into().unwrap());
        let sequence = u32::from_be_bytes(buf[16..20].try_into().unwrap());
        let timestamp_us = u64::from_be_bytes(buf[20..28].try_into().unwrap());
        Ok(Self {
            version,
            stream_id,
            flags,
            payload_len,
            session_token,
            sequence,
            timestamp_us,
        })
    }

    /// Derives the 8-byte session token from a 16-byte session ID.
    pub fn session_token_from_id(session_id: &[u8; 16]) -> u64 {
        u64::from_be_bytes(session_id[0..8].try_into().unwrap())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::constants::{AUDIO_FLAG_DISCONTINUITY, FLAG_ENCRYPTED};

    #[test]
    fn control_frame_roundtrip_and_golden_header_bytes() {
        let session_id = [
            0x01, 0x23, 0x45, 0x67, 0x89, 0xAB, 0xCD, 0xEF, 0x10, 0x32, 0x54, 0x76, 0x98, 0xBA,
            0xDC, 0xFE,
        ];
        let payload = br#"{"ping_id":42,"client_timestamp_us":1000}"#.to_vec();
        let frame = ControlFrame::new(
            MessageType::Ping,
            FLAG_ENCRYPTED,
            session_id,
            7,
            payload.clone(),
        )
        .unwrap();

        let encoded = frame.encode();
        assert_eq!(&encoded[0..4], b"WLNK");
        assert_eq!(encoded[4], 1);
        assert_eq!(encoded[5], 0x31);
        assert_eq!(&encoded[6..8], &[0x00, 0x01]);
        assert_eq!(&encoded[8..24], &session_id);
        assert_eq!(&encoded[24..32], &7u64.to_be_bytes());
        assert_eq!(&encoded[32..36], &(payload.len() as u32).to_be_bytes());

        let decoded = ControlFrame::decode(&encoded).unwrap();
        assert_eq!(decoded, frame);
    }

    #[test]
    fn rejects_invalid_magic_and_oversized_control_frame() {
        let mut bad = vec![0u8; CONTROL_HEADER_LEN];
        bad[0..4].copy_from_slice(b"NOPE");
        assert!(matches!(
            ControlHeader::from_bytes(&bad),
            Err(ProtocolError::InvalidMagic { .. })
        ));

        let huge = vec![0u8; MAX_CONTROL_PAYLOAD_LEN + 1];
        assert!(matches!(
            ControlFrame::new(MessageType::Ping, 0, [0u8; 16], 1, huge),
            Err(ProtocolError::PayloadTooLarge { .. })
        ));
    }

    #[test]
    fn discovery_frame_roundtrip_and_exact_length_check() {
        let payload = br#"{"protocol":"wavelink"}"#.to_vec();
        let frame = DiscoveryFrame::new(MessageType::Discover, 99, payload).unwrap();
        let mut encoded = frame.encode();
        assert_eq!(DiscoveryFrame::decode(&encoded).unwrap(), frame);

        // Trailing garbage byte must be rejected
        encoded.push(0xFF);
        assert!(matches!(
            DiscoveryFrame::decode(&encoded),
            Err(ProtocolError::LengthMismatch { .. })
        ));
    }

    #[test]
    fn audio_header_roundtrip_and_bounds() {
        let session_id = [0xAAu8; 16];
        let hdr = AudioPacketHeader {
            version: PROTOCOL_VERSION,
            stream_id: AudioStreamId::AndroidMicToDesktop,
            flags: AUDIO_FLAG_DISCONTINUITY,
            payload_len: 120,
            session_token: AudioPacketHeader::session_token_from_id(&session_id),
            sequence: 123456,
            timestamp_us: 987_654_321,
        };
        let mut datagram = Vec::with_capacity(AUDIO_HEADER_LEN + 120 + AEAD_TAG_LEN);
        datagram.extend_from_slice(&hdr.to_bytes());
        datagram.extend_from_slice(&[0x55u8; 120 + AEAD_TAG_LEN]);

        let parsed = AudioPacketHeader::from_bytes(&datagram).unwrap();
        assert_eq!(parsed, hdr);
        assert_eq!(parsed.stream_flags_byte(), 0x05);
    }

    #[test]
    fn audio_config_validation() {
        let mut cfg = crate::AudioConfig::default();
        assert!(cfg.validate().is_ok());
        assert_eq!(cfg.opus_sample_rate(), 48_000);
        assert_eq!(cfg.opus_frame_samples_per_channel(), 960);

        cfg.sample_rate = 44_100;
        assert!(cfg.validate().is_ok());
        assert_eq!(cfg.opus_sample_rate(), 48_000);
        assert_eq!(cfg.pcm_frame_samples_per_channel(), 882);

        cfg.sample_rate = 32_000;
        assert!(cfg.validate().is_err());
    }
}
