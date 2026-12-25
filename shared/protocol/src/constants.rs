//! Protocol constants shared across Desktop (Rust) and Android (Kotlin).

/// Wire protocol version.
pub const PROTOCOL_VERSION: u8 = 1;

/// Magic header for discovery and TCP control frames (`"WLNK"`).
pub const CONTROL_MAGIC: [u8; 4] = *b"WLNK";

/// Magic header for encrypted UDP audio packets (`"WLAU"`).
pub const AUDIO_MAGIC: [u8; 4] = *b"WLAU";

/// DNS-SD / mDNS service type.
pub const MDNS_SERVICE_TYPE: &str = "_wavelink._tcp.local.";

/// Default TCP control listening port.
pub const DEFAULT_CONTROL_PORT: u16 = 48200;

/// UDP fallback discovery port.
pub const DISCOVERY_UDP_PORT: u16 = 48201;

/// Controlled LAN multicast group for UDP discovery fallback (TTL = 1).
pub const DISCOVERY_MULTICAST_V4: [u8; 4] = [239, 255, 48, 20];

/// Protocol identifier string used inside discovery payloads.
pub const PROTOCOL_IDENTIFIER: &str = "wavelink";

/// Discovery binary header size in bytes.
pub const DISCOVERY_HEADER_LEN: usize = 16;

/// Maximum permitted UDP discovery payload size in bytes.
pub const MAX_DISCOVERY_PAYLOAD_LEN: usize = 2048;

/// TCP control binary header size in bytes.
pub const CONTROL_HEADER_LEN: usize = 36;

/// Maximum permitted TCP control payload size in bytes (64 KiB).
pub const MAX_CONTROL_PAYLOAD_LEN: usize = 65_536;

/// UDP audio binary header size in bytes (authenticated as AEAD AAD).
pub const AUDIO_HEADER_LEN: usize = 28;

/// Poly1305 AEAD authentication tag length in bytes.
pub const AEAD_TAG_LEN: usize = 16;

/// Maximum permitted Opus frame payload size inside a single UDP packet (avoids IPv4 fragmentation).
pub const MAX_AUDIO_PAYLOAD_LEN: usize = 1400;

/// Control frame flag indicating payload is ChaCha20-Poly1305 encrypted.
pub const FLAG_ENCRYPTED: u16 = 0x0001;

/// Audio stream flag indicating stream reset / discontinuity.
pub const AUDIO_FLAG_DISCONTINUITY: u8 = 0x04;

/// Audio stream flag indicating DTX / silence frame.
pub const AUDIO_FLAG_DTX_SILENCE: u8 = 0x08;

/// Pairing code validity window in seconds.
pub const PAIRING_CODE_TTL_SECS: u64 = 60;

/// Maximum failed pairing code attempts before rate-limit lockout.
pub const MAX_PAIRING_ATTEMPTS: u8 = 3;

/// Supported audio sample rates in Hz.
pub const SUPPORTED_SAMPLE_RATES: [u32; 4] = [16_000, 24_000, 44_100, 48_000];

/// Supported Opus bitrates in bits per second.
pub const SUPPORTED_BITRATES: [u32; 6] = [32_000, 64_000, 96_000, 128_000, 192_000, 256_000];

/// Supported channel counts (Mono, Stereo).
pub const SUPPORTED_CHANNELS: [u8; 2] = [1, 2];

/// Supported Opus frame durations in milliseconds.
pub const SUPPORTED_FRAME_DURATIONS_MS: [u16; 2] = [10, 20];
