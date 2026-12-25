//! Embedded LAN QR Direct Web Bridge — lets ANY phone (Android or iPhone/iOS) listen to
//! real-time desktop audio directly in the mobile browser by scanning a QR code, with zero
//! phone app installation required.
//!
//! v0.3.0 Production Audio, Phone-Only Routing & End-to-End Security:
//! - End-to-End `ChaCha20-Poly1305` AEAD encryption (RFC 8439) on every WebSocket audio frame
//!   (`WLE3` header + monotonic 64-bit counter bound as AAD + 16-byte Poly1305 MAC tag).
//! - Zero-leak QR URL fragment key (`/#k=<256-bit key>`): per RFC 3986, URL fragments are NEVER
//!   transmitted over HTTP `GET /`, preventing passive Wi-Fi sniffing of the encryption key.
//! - Domain-separated SHA-256 key derivation (`auth_token` vs `aead_key`).
//! - Optional Host Approval Gate (`require_approval`) with 4-digit matching verification code
//!   plus configurable Max Connected Phones limit (default 1) & per-IP rate limiting.
//! - 3 single-MTU (1,011 bytes encrypted < 1,460 MSS) IMA-ADPCM quality tiers:
//!     * HD Studio:    48 kHz Stereo, 20ms frames (~404 kbps, 50 pkt/s)
//!     * Balanced:     32 kHz Stereo, 30ms frames (~269 kbps, 33 pkt/s) [Recommended Default]
//!     * Ultra-Smooth: 24 kHz Stereo, 40ms frames (~202 kbps, 25 pkt/s) with 5-tap Hann anti-alias FIR
//! - Phone-Only mode (`mute_desktop_speakers`, default ON) using native PipeWire `WaveLink Virtual Speaker`.
//! - Tight 32 KB `SO_SNDBUF` + `TCP_NODELAY` + stale-frame shedding eliminates TCP bufferbloat.

use base64::engine::general_purpose::{STANDARD as B64_STD, URL_SAFE_NO_PAD};
use base64::Engine;
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Nonce};
use futures_util::{SinkExt, StreamExt};
use parking_lot::{Mutex, RwLock};
use qrcode::render::svg;
use qrcode::QrCode;
use rand::rngs::OsRng;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha1::Sha1;
use sha2::{Digest, Sha256};
use socket2::SockRef;
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use subtle::ConstantTimeEq;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{broadcast, watch};
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tokio_tungstenite::tungstenite::protocol::{CloseFrame, Role};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::WebSocketStream;
use tracing::{info, warn};
use wavelink_audio::CaptureSourceKind;

pub const DEFAULT_WEB_BRIDGE_PORT: u16 = 48210;
const WS_MAGIC_GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
const MAX_HTTP_HEADER_BYTES: usize = 8 * 1024;
const RATE_LIMIT_MAX_FAILURES: u32 = 8;
const RATE_LIMIT_WINDOW_SECS: u64 = 60;
const WS_TCP_SEND_BUF_BYTES: usize = 32 * 1024;

const WEB_PLAYER_HTML: &str = include_str!("web_player.html");
const WEB_CRYPTO_JS: &str = include_str!("web_crypto.min.js");
const FAVICON_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64"><defs><linearGradient id="g" x1="0" y1="0" x2="1" y2="1"><stop offset="0%" stop-color="#6d28d9"/><stop offset="100%" stop-color="#a78bfa"/></linearGradient></defs><rect width="64" height="64" rx="16" fill="url(#g)"/><g stroke="#fff" stroke-width="5" stroke-linecap="round"><line x1="14" y1="32" x2="14" y2="32"/><line x1="23" y1="22" x2="23" y2="42"/><line x1="32" y1="14" x2="32" y2="50"/><line x1="41" y1="22" x2="41" y2="42"/><line x1="50" y1="32" x2="50" y2="32"/></g></svg>"##;

// Standard IMA-ADPCM lookup tables (DVI/Intel ADPCM specification)
const IMA_INDEX_TABLE: [i32; 16] = [
    -1, -1, -1, -1, 2, 4, 6, 8, -1, -1, -1, -1, 2, 4, 6, 8,
];

const IMA_STEP_TABLE: [i32; 89] = [
    7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66,
    73, 80, 88, 97, 107, 118, 130, 143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408,
    449, 494, 544, 598, 658, 724, 796, 876, 963, 1060, 1166, 1282, 1411, 1552, 1707, 1878, 2066,
    2272, 2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358, 5894, 6484, 7132, 7845, 8630,
    9493, 10442, 11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623, 27086, 29794,
    32767,
];

#[derive(Debug, Clone, Copy, Default)]
struct ImaChannelState {
    predictor: i32,
    step_index: i32,
}

impl ImaChannelState {
    #[inline]
    fn encode_sample(&mut self, sample: i16) -> u8 {
        let step = IMA_STEP_TABLE[self.step_index as usize];
        let mut diff = sample as i32 - self.predictor;
        let mut code: u8 = 0;
        if diff < 0 {
            code = 8;
            diff = -diff;
        }
        let mut vpdiff = step >> 3;
        if diff >= step {
            code |= 4;
            diff -= step;
            vpdiff += step;
        }
        let step2 = step >> 1;
        if diff >= step2 {
            code |= 2;
            diff -= step2;
            vpdiff += step2;
        }
        let step4 = step >> 2;
        if diff >= step4 {
            code |= 1;
            vpdiff += step4;
        }
        if (code & 8) != 0 {
            self.predictor = (self.predictor - vpdiff).clamp(-32768, 32767);
        } else {
            self.predictor = (self.predictor + vpdiff).clamp(-32768, 32767);
        }
        self.step_index = (self.step_index + IMA_INDEX_TABLE[code as usize]).clamp(0, 88);
        code
    }
}

/// Encodes interleaved f32 PCM samples into a self-contained `WLA2` IMA-ADPCM plaintext frame.
fn encode_wla2_adpcm(
    seq: u32,
    sample_rate: u32,
    channels: u8,
    samples_f32: &[f32],
    state_l: &mut ImaChannelState,
    state_r: &mut ImaChannelState,
) -> Option<Vec<u8>> {
    let ch = channels as usize;
    if ch == 0 || ch > 2 || samples_f32.len() < ch {
        return None;
    }
    let frames = samples_f32.len() / ch;
    if frames == 0 || frames > u16::MAX as usize {
        return None;
    }

    #[inline]
    fn f32_to_i16(s: f32) -> i16 {
        (s.clamp(-1.0, 1.0) * 32767.0).round() as i16
    }

    let first_l = f32_to_i16(samples_f32[0]);
    let first_r = if ch == 2 { f32_to_i16(samples_f32[1]) } else { 0 };
    state_l.predictor = first_l as i32;
    state_r.predictor = first_r as i32;
    let init_idx_l = state_l.step_index.clamp(0, 88) as u8;
    let init_idx_r = state_r.step_index.clamp(0, 88) as u8;

    let rem = frames - 1;
    let payload_len = if ch == 2 { rem } else { rem.div_ceil(2) };
    let mut pkt = Vec::with_capacity(24 + payload_len);
    pkt.extend_from_slice(b"WLA2");
    pkt.extend_from_slice(&seq.to_le_bytes());
    pkt.extend_from_slice(&sample_rate.to_le_bytes());
    pkt.push(channels);
    pkt.push(2u8); // codec 2 = IMA-ADPCM
    pkt.extend_from_slice(&(frames as u16).to_le_bytes());
    pkt.extend_from_slice(&first_l.to_le_bytes());
    pkt.push(init_idx_l);
    pkt.push(0u8);
    pkt.extend_from_slice(&first_r.to_le_bytes());
    pkt.push(init_idx_r);
    pkt.push(0u8);

    if ch == 2 {
        for i in 1..frames {
            let sl = f32_to_i16(samples_f32[i * 2]);
            let sr = f32_to_i16(samples_f32[i * 2 + 1]);
            let nl = state_l.encode_sample(sl);
            let nr = state_r.encode_sample(sr);
            pkt.push((nl & 0x0F) | ((nr & 0x0F) << 4));
        }
    } else {
        let mut i = 1;
        while i < frames {
            let n0 = state_l.encode_sample(f32_to_i16(samples_f32[i]));
            let n1 = if i + 1 < frames {
                state_l.encode_sample(f32_to_i16(samples_f32[i + 1]))
            } else {
                0
            };
            pkt.push((n0 & 0x0F) | ((n1 & 0x0F) << 4));
            i += 2;
        }
    }

    Some(pkt)
}

/// Encrypts a `WLA2` audio frame into an authenticated `WLE3` ChaCha20-Poly1305 AEAD packet:
/// `[0..4] = b"WLE3"`, `[4..12] = counter (u64 LE)`, `[12..] = ciphertext || 16-byte Poly1305 tag`.
fn encrypt_wle3(aead_key: &[u8; 32], counter: u64, plaintext: &[u8]) -> Option<Vec<u8>> {
    let cipher = ChaCha20Poly1305::new(aead_key.into());
    let mut header = [0u8; 12];
    header[0..4].copy_from_slice(b"WLE3");
    header[4..12].copy_from_slice(&counter.to_le_bytes());

    let mut nonce_bytes = [0u8; 12];
    nonce_bytes[4..12].copy_from_slice(&counter.to_le_bytes());
    let nonce = Nonce::from_slice(&nonce_bytes);

    let ct = cipher
        .encrypt(
            nonce,
            Payload {
                msg: plaintext,
                aad: &header,
            },
        )
        .ok()?;
    let mut out = Vec::with_capacity(12 + ct.len());
    out.extend_from_slice(&header);
    out.extend_from_slice(&ct);
    Some(out)
}

struct DerivedSessionCrypto {
    master_key_b64: String,
    auth_token: String,
    aead_key: [u8; 32],
}

impl DerivedSessionCrypto {
    fn generate() -> Self {
        let mut master = [0u8; 32];
        OsRng.fill_bytes(&mut master);
        Self::from_master_bytes(&master)
    }

    fn from_master_bytes(master: &[u8; 32]) -> Self {
        let master_key_b64 = URL_SAFE_NO_PAD.encode(master);

        let mut h_auth = Sha256::new();
        h_auth.update(b"wavelink-web-auth-v3:");
        h_auth.update(master);
        let auth_digest = h_auth.finalize();
        let auth_token = URL_SAFE_NO_PAD.encode(&auth_digest[..24]);

        let mut h_aead = Sha256::new();
        h_aead.update(b"wavelink-web-aead-v3:");
        h_aead.update(master);
        let aead_digest = h_aead.finalize();
        let mut aead_key = [0u8; 32];
        aead_key.copy_from_slice(&aead_digest);

        Self {
            master_key_b64,
            auth_token,
            aead_key,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WebAudioSource {
    SystemAudio,
    DesktopMic,
}

impl WebAudioSource {
    pub fn to_capture_kind(self) -> CaptureSourceKind {
        match self {
            WebAudioSource::SystemAudio => CaptureSourceKind::SystemAudio,
            WebAudioSource::DesktopMic => CaptureSourceKind::DesktopMicrophone,
        }
    }

    pub fn as_wire_str(self) -> &'static str {
        match self {
            WebAudioSource::SystemAudio => "system_audio",
            WebAudioSource::DesktopMic => "desktop_mic",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WebQualityTier {
    /// 24 kHz Stereo IMA-ADPCM + 5-tap Hann FIR, 40ms frames (~202 kbps encrypted, 25 pkt/s)
    Smooth,
    /// 32 kHz Stereo IMA-ADPCM, 30ms frames (~269 kbps encrypted, 33 pkt/s) — Recommended Default
    Balanced,
    /// 48 kHz Stereo IMA-ADPCM, 20ms frames (~404 kbps encrypted, 50 pkt/s) — Full Studio Band
    Hd,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebListenerInfo {
    pub id: u64,
    pub label: String,
    pub ip: String,
    pub listening: bool,
    pub approved: bool,
    pub verify_code: String,
    pub connected_secs: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebBridgeStatus {
    pub enabled: bool,
    pub running: bool,
    pub port: u16,
    pub source: WebAudioSource,
    pub mute_desktop_speakers: bool,
    pub require_approval: bool,
    pub max_listeners: usize,
    pub e2e_encrypted: bool,
    pub streaming: bool,
    pub paused: bool,
    pub volume: f32,
    pub muted: bool,
    pub access_code: String,
    pub selected_ip: Option<String>,
    pub available_ips: Vec<String>,
    pub primary_url: Option<String>,
    pub display_url: Option<String>,
    pub qr_svg: Option<String>,
    pub listeners: Vec<WebListenerInfo>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ApprovalSignal {
    Pending,
    Approved,
    Rejected,
}

struct ListenerHandle {
    id: u64,
    label: String,
    ip: String,
    connected_at: Instant,
    listening: bool,
    approved: bool,
    verify_code: String,
    approval_tx: watch::Sender<ApprovalSignal>,
    kick_tx: watch::Sender<Option<u16>>,
}

struct EncoderState {
    hd_l: ImaChannelState,
    hd_r: ImaChannelState,
    bal_l: ImaChannelState,
    bal_r: ImaChannelState,
    smooth_l: ImaChannelState,
    smooth_r: ImaChannelState,
    /// Coalesces 32 kHz resampled samples into 30ms (960 frames) single-MTU packets.
    bal_accum: Vec<f32>,
    bal_rate: u32,
    bal_channels: u8,
    /// Coalesces 24 kHz Hann-filtered samples into 40ms (960 frames) single-MTU packets.
    smooth_accum: Vec<f32>,
    smooth_rate: u32,
    smooth_channels: u8,
}

impl Default for EncoderState {
    fn default() -> Self {
        Self {
            hd_l: ImaChannelState::default(),
            hd_r: ImaChannelState::default(),
            bal_l: ImaChannelState::default(),
            bal_r: ImaChannelState::default(),
            smooth_l: ImaChannelState::default(),
            smooth_r: ImaChannelState::default(),
            bal_accum: Vec::with_capacity(2048),
            bal_rate: 0,
            bal_channels: 0,
            smooth_accum: Vec::with_capacity(2048),
            smooth_rate: 0,
            smooth_channels: 0,
        }
    }
}

/// Callback interface connecting the Web Bridge to DesktopController's AudioEngine & UI notifier.
pub trait WebBridgeHooks: Send + Sync {
    fn device_name(&self) -> String;
    fn available_lan_ips(&self) -> Vec<String>;
    fn start_web_capture(
        &self,
        source: WebAudioSource,
        mute_desktop_speakers: bool,
    ) -> Result<(), String>;
    fn stop_web_capture(&self);
    fn is_web_capturing(&self) -> bool;
    fn on_web_bridge_changed(&self);
    fn focus_main_window(&self);
}

pub struct WebBridge {
    port: RwLock<u16>,
    running: AtomicBool,
    enabled: AtomicBool,
    source: RwLock<WebAudioSource>,
    /// Phone-Only mode: ON by default! Routes desktop audio exclusively to WaveLink Virtual Speaker.
    mute_desktop_speakers: AtomicBool,
    /// Optional Host Approval gate: when ON, every new phone must be manually approved on PC.
    require_approval: AtomicBool,
    /// Maximum simultaneous browser listeners (default 1 for maximum LAN privacy).
    max_listeners: AtomicUsize,
    paused: AtomicBool,
    volume: RwLock<f32>,
    muted: AtomicBool,
    selected_ip: RwLock<Option<String>>,
    crypto: RwLock<DerivedSessionCrypto>,
    access_code: RwLock<String>,
    local_focus_secret: RwLock<Option<String>>,
    qr_cache: Mutex<Option<(String, String)>>,
    next_listener_id: AtomicU64,
    listeners: RwLock<HashMap<u64, ListenerHandle>>,
    hd_tx: broadcast::Sender<Arc<Vec<u8>>>,
    bal_tx: broadcast::Sender<Arc<Vec<u8>>>,
    smooth_tx: broadcast::Sender<Arc<Vec<u8>>>,
    hd_seq: AtomicU32,
    bal_seq: AtomicU32,
    smooth_seq: AtomicU32,
    aead_counter: AtomicU64,
    encoder: Mutex<EncoderState>,
    rate_limiter: Mutex<HashMap<IpAddr, (u32, Instant)>>,
    shutdown_tx: watch::Sender<bool>,
    hooks: RwLock<Option<Arc<dyn WebBridgeHooks>>>,
}

impl WebBridge {
    pub fn new() -> Arc<Self> {
        let (hd_tx, _) = broadcast::channel(16);
        let (bal_tx, _) = broadcast::channel(16);
        let (smooth_tx, _) = broadcast::channel(16);
        let (shutdown_tx, _) = watch::channel(false);
        Arc::new(Self {
            port: RwLock::new(DEFAULT_WEB_BRIDGE_PORT),
            running: AtomicBool::new(false),
            enabled: AtomicBool::new(true),
            source: RwLock::new(WebAudioSource::SystemAudio),
            mute_desktop_speakers: AtomicBool::new(true),
            require_approval: AtomicBool::new(false),
            max_listeners: AtomicUsize::new(1),
            paused: AtomicBool::new(false),
            volume: RwLock::new(1.0),
            muted: AtomicBool::new(false),
            selected_ip: RwLock::new(None),
            crypto: RwLock::new(DerivedSessionCrypto::generate()),
            access_code: RwLock::new(generate_access_code()),
            local_focus_secret: RwLock::new(None),
            qr_cache: Mutex::new(None),
            next_listener_id: AtomicU64::new(1),
            listeners: RwLock::new(HashMap::new()),
            hd_tx,
            bal_tx,
            smooth_tx,
            hd_seq: AtomicU32::new(1),
            bal_seq: AtomicU32::new(1),
            smooth_seq: AtomicU32::new(1),
            aead_counter: AtomicU64::new(1),
            encoder: Mutex::new(EncoderState::default()),
            rate_limiter: Mutex::new(HashMap::new()),
            shutdown_tx,
            hooks: RwLock::new(None),
        })
    }

    pub fn set_local_focus_secret(&self, secret: String) {
        *self.local_focus_secret.write() = Some(secret);
    }

    /// Starts the local HTTP + E2EE WebSocket server on `preferred_port` (falling back to ephemeral).
    pub async fn start(
        self: &Arc<Self>,
        preferred_port: u16,
        hooks: Arc<dyn WebBridgeHooks>,
    ) -> Result<u16, String> {
        *self.hooks.write() = Some(hooks);
        let listener = match TcpListener::bind(("0.0.0.0", preferred_port)).await {
            Ok(l) => l,
            Err(_) => TcpListener::bind(("0.0.0.0", 0))
                .await
                .map_err(|e| format!("Failed to bind QR Web Receiver port: {e}"))?,
        };
        let actual_port = listener
            .local_addr()
            .map(|a| a.port())
            .unwrap_or(preferred_port);
        *self.port.write() = actual_port;
        self.running.store(true, Ordering::SeqCst);
        info!("WaveLink E2EE QR Web Receiver listening on http://0.0.0.0:{actual_port}");

        let bridge = Arc::clone(self);
        let mut shutdown_rx = self.shutdown_tx.subscribe();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = shutdown_rx.changed() => {
                        if *shutdown_rx.borrow() {
                            break;
                        }
                    }
                    accepted = listener.accept() => {
                        match accepted {
                            Ok((stream, remote)) => {
                                let _ = stream.set_nodelay(true);
                                let sock_ref = SockRef::from(&stream);
                                let _ = sock_ref.set_send_buffer_size(WS_TCP_SEND_BUF_BYTES);
                                let b = Arc::clone(&bridge);
                                tokio::spawn(async move {
                                    b.handle_connection(stream, remote).await;
                                });
                            }
                            Err(e) => {
                                warn!("Web Bridge accept error: {e}");
                                tokio::time::sleep(Duration::from_millis(150)).await;
                            }
                        }
                    }
                }
            }
            bridge.running.store(false, Ordering::SeqCst);
        });

        self.notify_changed();
        Ok(actual_port)
    }

    /// Encodes & ChaCha20-Poly1305 encrypts a captured PCM f32 frame for active quality tiers.
    pub fn push_pcm_frame(&self, sample_rate: u32, channels: u8, samples_f32: &[f32]) {
        let want_hd = self.hd_tx.receiver_count() > 0;
        let want_bal = self.bal_tx.receiver_count() > 0;
        let want_smooth = self.smooth_tx.receiver_count() > 0;
        if (!want_hd && !want_bal && !want_smooth)
            || samples_f32.is_empty()
            || channels == 0
            || channels > 2
        {
            return;
        }

        let aead_key = self.crypto.read().aead_key;
        let mut enc = self.encoder.lock();
        let ch = channels as usize;

        // 1. HD Studio tier: 48 kHz (native rate), 20ms frames -> 983B ADPCM + 28B AEAD = 1,011B
        if want_hd {
            let seq = self.hd_seq.fetch_add(1, Ordering::Relaxed);
            let EncoderState {
                ref mut hd_l,
                ref mut hd_r,
                ..
            } = *enc;
            if let Some(plain) =
                encode_wla2_adpcm(seq, sample_rate, channels, samples_f32, hd_l, hd_r)
            {
                let ctr = self.aead_counter.fetch_add(1, Ordering::Relaxed);
                if let Some(ct) = encrypt_wle3(&aead_key, ctr, &plain) {
                    let _ = self.hd_tx.send(Arc::new(ct));
                }
            }
        }

        // 2. Balanced tier (Recommended Default): 32 kHz (3:2 resample from 48 kHz), 30ms frames = 960 frames -> 1,011B
        if want_bal {
            let (target_rate, resample_3_2) = if sample_rate == 48_000 {
                (32_000u32, true)
            } else {
                (sample_rate, false)
            };

            if enc.bal_rate != target_rate || enc.bal_channels != channels {
                enc.bal_accum.clear();
                enc.bal_rate = target_rate;
                enc.bal_channels = channels;
            }

            if resample_3_2 {
                // Exact 3:2 rational decimation (3 input frames -> 2 output frames) with gentle anti-alias kernel
                let in_frames = samples_f32.len() / ch;
                let groups = in_frames / 3;
                enc.bal_accum.reserve(groups * 2 * ch);
                if ch == 2 {
                    for g in 0..groups {
                        let b = g * 6;
                        let (l0, r0) = (samples_f32[b], samples_f32[b + 1]);
                        let (l1, r1) = (samples_f32[b + 2], samples_f32[b + 3]);
                        let (l2, r2) = (samples_f32[b + 4], samples_f32[b + 5]);
                        // Sample 0 at t=0.25, Sample 1 at t=1.75 (symmetric linear-phase 3:2 downsampler)
                        enc.bal_accum.push(l0 * 0.75 + l1 * 0.25);
                        enc.bal_accum.push(r0 * 0.75 + r1 * 0.25);
                        enc.bal_accum.push(l1 * 0.25 + l2 * 0.75);
                        enc.bal_accum.push(r1 * 0.25 + r2 * 0.75);
                    }
                } else {
                    for g in 0..groups {
                        let b = g * 3;
                        let (s0, s1, s2) = (samples_f32[b], samples_f32[b + 1], samples_f32[b + 2]);
                        enc.bal_accum.push(s0 * 0.75 + s1 * 0.25);
                        enc.bal_accum.push(s1 * 0.25 + s2 * 0.75);
                    }
                }
            } else {
                enc.bal_accum.extend_from_slice(samples_f32);
            }

            let target_frames = ((target_rate as usize) * 30) / 1000; // 960 frames @ 32 kHz
            let target_samples = target_frames * ch;
            while enc.bal_accum.len() >= target_samples {
                let chunk: Vec<f32> = enc.bal_accum.drain(..target_samples).collect();
                let seq = self.bal_seq.fetch_add(1, Ordering::Relaxed);
                let EncoderState {
                    ref mut bal_l,
                    ref mut bal_r,
                    ..
                } = *enc;
                if let Some(plain) =
                    encode_wla2_adpcm(seq, target_rate, channels, &chunk, bal_l, bal_r)
                {
                    let ctr = self.aead_counter.fetch_add(1, Ordering::Relaxed);
                    if let Some(ct) = encrypt_wle3(&aead_key, ctr, &plain) {
                        let _ = self.bal_tx.send(Arc::new(ct));
                    }
                }
            }
        }

        // 3. Ultra-Smooth tier: 24 kHz with 5-tap Hann low-pass anti-alias FIR, 40ms frames = 960 frames -> 1,011B
        if want_smooth {
            let (target_rate, decimate) = if sample_rate >= 44_100 {
                (sample_rate / 2, true)
            } else {
                (sample_rate, false)
            };

            if enc.smooth_rate != target_rate || enc.smooth_channels != channels {
                enc.smooth_accum.clear();
                enc.smooth_rate = target_rate;
                enc.smooth_channels = channels;
            }

            if decimate {
                // 5-tap Hann low-pass FIR [1/16, 4/16, 6/16, 4/16, 1/16] removes ultrasonic aliasing before 2:1 decimation
                let in_frames = samples_f32.len() / ch;
                let pairs = in_frames / 2;
                enc.smooth_accum.reserve(pairs * ch);
                let sample_at = |f: isize, c: usize| -> f32 {
                    let clamped = f.clamp(0, (in_frames as isize) - 1) as usize;
                    samples_f32[clamped * ch + c]
                };
                for p in 0..pairs {
                    let center = (p * 2) as isize;
                    for c in 0..ch {
                        let y = sample_at(center - 2, c) * 0.0625
                            + sample_at(center - 1, c) * 0.25
                            + sample_at(center, c) * 0.375
                            + sample_at(center + 1, c) * 0.25
                            + sample_at(center + 2, c) * 0.0625;
                        enc.smooth_accum.push(y);
                    }
                }
            } else {
                enc.smooth_accum.extend_from_slice(samples_f32);
            }

            let target_frames = ((target_rate as usize) * 40) / 1000;
            let target_samples = target_frames * ch;
            while enc.smooth_accum.len() >= target_samples {
                let chunk: Vec<f32> = enc.smooth_accum.drain(..target_samples).collect();
                let seq = self.smooth_seq.fetch_add(1, Ordering::Relaxed);
                let EncoderState {
                    ref mut smooth_l,
                    ref mut smooth_r,
                    ..
                } = *enc;
                if let Some(plain) =
                    encode_wla2_adpcm(seq, target_rate, channels, &chunk, smooth_l, smooth_r)
                {
                    let ctr = self.aead_counter.fetch_add(1, Ordering::Relaxed);
                    if let Some(ct) = encrypt_wle3(&aead_key, ctr, &plain) {
                        let _ = self.smooth_tx.send(Arc::new(ct));
                    }
                }
            }
        }
    }

    pub fn set_enabled(&self, enabled: bool) {
        self.enabled.store(enabled, Ordering::SeqCst);
        if !enabled {
            self.disconnect_all_listeners(4003);
            if let Some(h) = self.hooks.read().as_ref() {
                h.stop_web_capture();
            }
        }
        self.notify_changed();
    }

    pub fn set_source(&self, source: WebAudioSource) -> Result<(), String> {
        *self.source.write() = source;
        self.restart_capture_if_active()?;
        self.notify_changed();
        Ok(())
    }

    /// Toggles Phone-Only Mode (muting laptop speakers via native PipeWire Virtual Speaker).
    pub fn set_mute_desktop_speakers(&self, mute_laptop: bool) -> Result<(), String> {
        self.mute_desktop_speakers
            .store(mute_laptop, Ordering::SeqCst);
        self.restart_capture_if_active()?;
        self.notify_changed();
        Ok(())
    }

    pub fn set_require_approval(&self, require: bool) {
        self.require_approval.store(require, Ordering::SeqCst);
        self.notify_changed();
    }

    pub fn set_max_listeners(&self, max: usize) {
        let clamped = max.clamp(1, 4);
        self.max_listeners.store(clamped, Ordering::SeqCst);
        self.notify_changed();
    }

    pub fn approve_listener(&self, listener_id: u64, approve: bool) {
        let mut guard = self.listeners.write();
        if let Some(entry) = guard.get_mut(&listener_id) {
            if approve {
                entry.approved = true;
                let _ = entry.approval_tx.send(ApprovalSignal::Approved);
            } else {
                let _ = entry.approval_tx.send(ApprovalSignal::Rejected);
                let _ = entry.kick_tx.send(Some(4003));
            }
        }
        drop(guard);
        self.notify_changed();
    }

    fn restart_capture_if_active(&self) -> Result<(), String> {
        if self.active_listener_count() > 0 {
            let src = *self.source.read();
            let mute_laptop = self.mute_desktop_speakers.load(Ordering::Relaxed);
            if let Some(h) = self.hooks.read().clone() {
                h.start_web_capture(src, mute_laptop)?;
            }
        }
        Ok(())
    }

    pub fn set_selected_ip(&self, ip: Option<String>) {
        *self.selected_ip.write() = ip.filter(|s| !s.trim().is_empty());
        self.notify_changed();
    }

    pub fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::Relaxed);
        self.notify_changed();
    }

    pub fn set_audio_controls(&self, volume: f32, muted: bool) {
        *self.volume.write() = volume.clamp(0.0, 2.0);
        self.muted.store(muted, Ordering::Relaxed);
        self.notify_changed();
    }

    /// Rotates the 256-bit ChaCha20-Poly1305 key, QR code, and 6-digit code, immediately kicking all listeners.
    pub fn rotate_credentials(&self) {
        *self.crypto.write() = DerivedSessionCrypto::generate();
        *self.access_code.write() = generate_access_code();
        self.aead_counter.store(1, Ordering::SeqCst);
        *self.qr_cache.lock() = None;
        self.disconnect_all_listeners(4001);
        if let Some(h) = self.hooks.read().as_ref() {
            h.stop_web_capture();
        }
        info!("Rotated WaveLink E2EE 256-bit QR key and 6-digit backup code");
        self.notify_changed();
    }

    pub fn kick_listener(&self, listener_id: u64) {
        if let Some(entry) = self.listeners.read().get(&listener_id) {
            let _ = entry.kick_tx.send(Some(4001));
        }
    }

    pub fn disconnect_all_listeners(&self, close_code: u16) {
        let guard = self.listeners.read();
        for entry in guard.values() {
            let _ = entry.kick_tx.send(Some(close_code));
        }
    }

    pub fn shutdown(&self) {
        self.disconnect_all_listeners(1001);
        let _ = self.shutdown_tx.send(true);
    }

    pub fn active_listener_count(&self) -> usize {
        self.listeners
            .read()
            .values()
            .filter(|l| l.listening && l.approved)
            .count()
    }

    fn cached_qr_svg(&self, full_url: &str) -> Option<String> {
        let mut cache = self.qr_cache.lock();
        if let Some((ref cached_url, ref cached_svg)) = *cache {
            if cached_url == full_url {
                return Some(cached_svg.clone());
            }
        }
        let svg = render_qr_svg(full_url)?;
        *cache = Some((full_url.to_string(), svg.clone()));
        Some(svg)
    }

    pub fn status(&self) -> WebBridgeStatus {
        let port = *self.port.read();
        let enabled = self.enabled.load(Ordering::Relaxed);
        let running = self.running.load(Ordering::Relaxed);
        let source = *self.source.read();
        let mute_desktop_speakers = self.mute_desktop_speakers.load(Ordering::Relaxed);
        let require_approval = self.require_approval.load(Ordering::Relaxed);
        let max_listeners = self.max_listeners.load(Ordering::Relaxed);
        let paused = self.paused.load(Ordering::Relaxed);
        let volume = *self.volume.read();
        let muted = self.muted.load(Ordering::Relaxed);
        let master_b64 = self.crypto.read().master_key_b64.clone();
        let access_code = self.access_code.read().clone();

        let (available_ips, streaming) = match self.hooks.read().as_ref() {
            Some(h) => (h.available_lan_ips(), h.is_web_capturing()),
            None => (Vec::new(), false),
        };

        let chosen_ip = {
            let sel = self.selected_ip.read().clone();
            match sel {
                Some(ip) if available_ips.contains(&ip) => Some(ip),
                _ => available_ips.first().cloned(),
            }
        };

        // Zero-Leak Security: 256-bit key lives in `#k=` URL fragment (NEVER sent over HTTP GET /)
        let (primary_url, display_url, qr_svg) = if enabled && running {
            if let Some(ref ip) = chosen_ip {
                let full_url = format!("http://{ip}:{port}/#k={master_b64}");
                let clean_url = format!("http://{ip}:{port}");
                let svg = self.cached_qr_svg(&full_url);
                (Some(full_url), Some(clean_url), svg)
            } else {
                (None, None, None)
            }
        } else {
            (None, None, None)
        };

        let mut listeners: Vec<WebListenerInfo> = self
            .listeners
            .read()
            .values()
            .map(|l| WebListenerInfo {
                id: l.id,
                label: l.label.clone(),
                ip: l.ip.clone(),
                listening: l.listening,
                approved: l.approved,
                verify_code: l.verify_code.clone(),
                connected_secs: l.connected_at.elapsed().as_secs(),
            })
            .collect();
        listeners.sort_by_key(|l| l.id);

        WebBridgeStatus {
            enabled,
            running,
            port,
            source,
            mute_desktop_speakers,
            require_approval,
            max_listeners,
            e2e_encrypted: true,
            streaming,
            paused,
            volume,
            muted,
            access_code,
            selected_ip: chosen_ip,
            available_ips,
            primary_url,
            display_url,
            qr_svg,
            listeners,
        }
    }

    fn verify_auth_token(&self, candidate: &str) -> bool {
        let expected = &self.crypto.read().auth_token;
        constant_time_eq_str(expected, candidate)
    }

    fn verify_access_code(&self, candidate: &str) -> bool {
        let expected = self.access_code.read();
        constant_time_eq_str(&expected, candidate)
    }

    fn verify_local_focus(&self, candidate: &str) -> bool {
        match self.local_focus_secret.read().as_deref() {
            Some(expected) => constant_time_eq_str(expected, candidate),
            None => false,
        }
    }

    fn check_rate_limit(&self, ip: IpAddr) -> bool {
        let mut map = self.rate_limiter.lock();
        if let Some((count, since)) = map.get(&ip) {
            if since.elapsed() < Duration::from_secs(RATE_LIMIT_WINDOW_SECS) {
                return *count < RATE_LIMIT_MAX_FAILURES;
            }
        }
        map.remove(&ip);
        true
    }

    fn record_auth_failure(&self, ip: IpAddr) {
        let mut map = self.rate_limiter.lock();
        let entry = map.entry(ip).or_insert((0, Instant::now()));
        if entry.1.elapsed() >= Duration::from_secs(RATE_LIMIT_WINDOW_SECS) {
            *entry = (1, Instant::now());
        } else {
            entry.0 = entry.0.saturating_add(1);
        }
    }

    fn notify_changed(&self) {
        if let Some(h) = self.hooks.read().as_ref() {
            h.on_web_bridge_changed();
        }
    }

    async fn handle_connection(self: Arc<Self>, mut stream: TcpStream, remote: SocketAddr) {
        let mut buf = Vec::with_capacity(2048);
        let mut tmp = [0u8; 2048];
        let header_end = loop {
            let n = match tokio::time::timeout(Duration::from_secs(10), stream.read(&mut tmp)).await
            {
                Ok(Ok(0)) | Err(_) | Ok(Err(_)) => return,
                Ok(Ok(n)) => n,
            };
            buf.extend_from_slice(&tmp[..n]);
            if let Some(pos) = find_header_end(&buf) {
                break pos;
            }
            if buf.len() > MAX_HTTP_HEADER_BYTES {
                let _ = write_http_response(
                    &mut stream,
                    "431 Request Header Fields Too Large",
                    "text/plain",
                    b"Header too large",
                )
                .await;
                return;
            }
        };

        let header_str = String::from_utf8_lossy(&buf[..header_end]).into_owned();
        let mut lines = header_str.split("\r\n");
        let Some(req_line) = lines.next() else {
            return;
        };
        let mut parts = req_line.split_whitespace();
        let (Some(method), Some(target)) = (parts.next(), parts.next()) else {
            return;
        };

        let mut headers = HashMap::new();
        for line in lines {
            if let Some((k, v)) = line.split_once(':') {
                headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
            }
        }

        let (path, query) = target.split_once('?').unwrap_or((target, ""));

        match (method, path) {
            ("GET", "/") | ("GET", "/index.html") => {
                let _ = write_http_response(
                    &mut stream,
                    "200 OK",
                    "text/html; charset=utf-8",
                    WEB_PLAYER_HTML.as_bytes(),
                )
                .await;
            }
            ("GET", "/crypto.js") => {
                let _ = write_http_response(
                    &mut stream,
                    "200 OK",
                    "application/javascript; charset=utf-8",
                    WEB_CRYPTO_JS.as_bytes(),
                )
                .await;
            }
            ("GET", "/favicon.svg") => {
                let _ = write_http_response(
                    &mut stream,
                    "200 OK",
                    "image/svg+xml",
                    FAVICON_SVG.as_bytes(),
                )
                .await;
            }
            ("POST", "/api/focus") if remote.ip().is_loopback() => {
                let sec = headers
                    .get("x-wavelink-focus")
                    .map(|s| s.as_str())
                    .unwrap_or("");
                if self.verify_local_focus(sec) {
                    if let Some(h) = self.hooks.read().as_ref() {
                        h.focus_main_window();
                    }
                    let _ = write_http_response(
                        &mut stream,
                        "200 OK",
                        "application/json",
                        br#"{"ok":true}"#,
                    )
                    .await;
                } else {
                    let _ = write_http_response(
                        &mut stream,
                        "403 Forbidden",
                        "text/plain",
                        b"Forbidden",
                    )
                    .await;
                }
            }
            ("POST", "/api/unlock") => {
                if !self.enabled.load(Ordering::Relaxed) {
                    let _ = write_http_response(
                        &mut stream,
                        "503 Service Unavailable",
                        "application/json",
                        br#"{"ok":false,"error":"QR Web Mode is disabled on the computer."}"#,
                    )
                    .await;
                    return;
                }
                if !self.check_rate_limit(remote.ip()) {
                    let _ = write_http_response(
                        &mut stream,
                        "429 Too Many Requests",
                        "application/json",
                        br#"{"ok":false,"error":"Too many attempts. Wait 1 minute."}"#,
                    )
                    .await;
                    return;
                }

                let content_len = headers
                    .get("content-length")
                    .and_then(|v| v.parse::<usize>().ok())
                    .unwrap_or(0)
                    .min(1024);
                let mut body = buf[header_end + 4..].to_vec();
                while body.len() < content_len {
                    let mut chunk = vec![0u8; content_len - body.len()];
                    match tokio::time::timeout(Duration::from_secs(5), stream.read(&mut chunk))
                        .await
                    {
                        Ok(Ok(0)) | Err(_) | Ok(Err(_)) => break,
                        Ok(Ok(n)) => body.extend_from_slice(&chunk[..n]),
                    }
                }
                body.truncate(content_len);

                #[derive(Deserialize)]
                struct UnlockReq {
                    code: String,
                }
                let parsed = serde_json::from_slice::<UnlockReq>(&body);
                match parsed {
                    Ok(req) if self.verify_access_code(req.code.trim()) => {
                        let key_b64 = self.crypto.read().master_key_b64.clone();
                        let resp = serde_json::json!({ "ok": true, "key": key_b64 }).to_string();
                        let _ = write_http_response(
                            &mut stream,
                            "200 OK",
                            "application/json",
                            resp.as_bytes(),
                        )
                        .await;
                    }
                    _ => {
                        self.record_auth_failure(remote.ip());
                        let _ = write_http_response(
                            &mut stream,
                            "401 Unauthorized",
                            "application/json",
                            br#"{"ok":false,"error":"Invalid 6-digit access code."}"#,
                        )
                        .await;
                    }
                }
            }
            ("GET", "/ws") => {
                if !self.enabled.load(Ordering::Relaxed) {
                    let _ = write_http_response(
                        &mut stream,
                        "503 Service Unavailable",
                        "text/plain",
                        b"QR Web Mode is disabled",
                    )
                    .await;
                    return;
                }
                if !self.check_rate_limit(remote.ip()) {
                    let _ = write_http_response(
                        &mut stream,
                        "429 Too Many Requests",
                        "text/plain",
                        b"Rate limited",
                    )
                    .await;
                    return;
                }

                let candidate_tok = extract_query_param(query, "t").unwrap_or_default();
                if !self.verify_auth_token(&candidate_tok) {
                    self.record_auth_failure(remote.ip());
                    let _ = write_http_response(
                        &mut stream,
                        "401 Unauthorized",
                        "text/plain",
                        b"Invalid or expired QR token",
                    )
                    .await;
                    return;
                }

                // Enforce configurable Max Listeners limit (default 1 phone for strict privacy)
                let max_l = self.max_listeners.load(Ordering::Relaxed);
                if self.listeners.read().len() >= max_l {
                    let _ = write_http_response(
                        &mut stream,
                        "429 Too Many Requests",
                        "text/plain",
                        b"Maximum connected phones limit reached on host",
                    )
                    .await;
                    return;
                }

                let is_upgrade = headers
                    .get("upgrade")
                    .map(|v| v.eq_ignore_ascii_case("websocket"))
                    .unwrap_or(false);
                let Some(ws_key) = headers.get("sec-websocket-key") else {
                    let _ = write_http_response(
                        &mut stream,
                        "400 Bad Request",
                        "text/plain",
                        b"Missing Sec-WebSocket-Key",
                    )
                    .await;
                    return;
                };
                if !is_upgrade {
                    let _ = write_http_response(
                        &mut stream,
                        "426 Upgrade Required",
                        "text/plain",
                        b"WebSocket upgrade required",
                    )
                    .await;
                    return;
                }

                let accept = compute_ws_accept(ws_key);
                let upgrade_resp = format!(
                    "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
                );
                if stream.write_all(upgrade_resp.as_bytes()).await.is_err() {
                    return;
                }

                let user_agent = headers.get("user-agent").cloned().unwrap_or_default();
                let label = describe_user_agent(&user_agent);
                let ws_stream = WebSocketStream::from_raw_socket(stream, Role::Server, None).await;
                self.run_ws_listener(ws_stream, remote, label).await;
            }
            _ => {
                let _ = write_http_response(
                    &mut stream,
                    "404 Not Found",
                    "text/plain",
                    b"Not Found",
                )
                .await;
            }
        }
    }

    fn subscribe_tier(&self, tier: WebQualityTier) -> broadcast::Receiver<Arc<Vec<u8>>> {
        match tier {
            WebQualityTier::Smooth => self.smooth_tx.subscribe(),
            WebQualityTier::Balanced => self.bal_tx.subscribe(),
            WebQualityTier::Hd => self.hd_tx.subscribe(),
        }
    }

    async fn run_ws_listener(
        self: Arc<Self>,
        mut ws: WebSocketStream<TcpStream>,
        remote: SocketAddr,
        label: String,
    ) {
        let id = self.next_listener_id.fetch_add(1, Ordering::Relaxed);
        let require_approval = self.require_approval.load(Ordering::Relaxed);
        let initially_approved = !require_approval;
        let verify_code = generate_4digit_code();
        let (kick_tx, mut kick_rx) = watch::channel::<Option<u16>>(None);
        let (approval_tx, mut approval_rx) = watch::channel(if initially_approved {
            ApprovalSignal::Approved
        } else {
            ApprovalSignal::Pending
        });

        {
            self.listeners.write().insert(
                id,
                ListenerHandle {
                    id,
                    label: label.clone(),
                    ip: remote.ip().to_string(),
                    connected_at: Instant::now(),
                    listening: false,
                    approved: initially_approved,
                    verify_code: verify_code.clone(),
                    approval_tx,
                    kick_tx,
                },
            );
        }
        info!(
            "E2EE QR listener #{id} connected: {label} ({}) approved={initially_approved}",
            remote.ip()
        );
        self.notify_changed();

        let device_name = self
            .hooks
            .read()
            .as_ref()
            .map(|h| h.device_name())
            .unwrap_or_else(|| "WaveLink Desktop".into());
        let hello = serde_json::json!({
            "type": "hello",
            "device_name": device_name,
            "source": self.source.read().as_wire_str(),
            "paused": self.paused.load(Ordering::Relaxed),
            "approved": initially_approved,
            "verify_code": verify_code,
            "e2ee": "chacha20poly1305",
            "mute_desktop": self.mute_desktop_speakers.load(Ordering::Relaxed),
            "listeners": self.listeners.read().len(),
        })
        .to_string();
        if ws.send(Message::Text(hello.into())).await.is_err() {
            self.remove_listener(id);
            return;
        }

        let mut tier = WebQualityTier::Balanced;
        let mut audio_rx: Option<broadcast::Receiver<Arc<Vec<u8>>>> = None;
        let mut is_listening = false;
        let mut is_approved = initially_approved;

        loop {
            tokio::select! {
                _ = kick_rx.changed() => {
                    let kick_code = *kick_rx.borrow();
                    if let Some(code) = kick_code {
                        if code == 4001 || code == 4003 {
                            let _ = ws.send(Message::Text(r#"{"type":"revoked"}"#.into())).await;
                        }
                        let _ = ws.send(Message::Close(Some(CloseFrame {
                            code: CloseCode::from(code),
                            reason: "Disconnected by host".into(),
                        }))).await;
                        break;
                    }
                }
                _ = approval_rx.changed(), if !is_approved => {
                    let sig = *approval_rx.borrow();
                    match sig {
                        ApprovalSignal::Approved => {
                            is_approved = true;
                            let _ = ws.send(Message::Text(r#"{"type":"approved"}"#.into())).await;
                            if is_listening {
                                audio_rx = Some(self.subscribe_tier(tier));
                                let src = *self.source.read();
                                let mute_laptop = self.mute_desktop_speakers.load(Ordering::Relaxed);
                                if let Some(h) = self.hooks.read().clone() {
                                    if !h.is_web_capturing() {
                                        let _ = h.start_web_capture(src, mute_laptop);
                                    }
                                }
                                self.notify_changed();
                            }
                        }
                        ApprovalSignal::Rejected => {
                            let _ = ws.send(Message::Text(r#"{"type":"revoked"}"#.into())).await;
                            break;
                        }
                        ApprovalSignal::Pending => {}
                    }
                }
                pkt = async {
                    match audio_rx.as_mut() {
                        Some(rx) => rx.recv().await,
                        None => std::future::pending().await,
                    }
                }, if is_listening && is_approved => {
                    match pkt {
                        Ok(mut latest) => {
                            // Anti-lag shedding: drop stale intermediate frames during Wi-Fi stalls
                            if let Some(rx) = audio_rx.as_mut() {
                                while rx.len() > 2 {
                                    match rx.try_recv() {
                                        Ok(newer) => latest = newer,
                                        Err(broadcast::error::TryRecvError::Lagged(_)) => continue,
                                        Err(_) => break,
                                    }
                                }
                            }
                            if ws.send(Message::Binary((*latest).clone().into())).await.is_err() {
                                break;
                            }
                        }
                        Err(broadcast::error::RecvError::Lagged(_)) => {}
                        Err(broadcast::error::RecvError::Closed) => break,
                    }
                }
                incoming = ws.next() => {
                    match incoming {
                        Some(Ok(Message::Text(txt))) => {
                            if let Ok(val) = serde_json::from_str::<serde_json::Value>(&txt) {
                                match val.get("type").and_then(|v| v.as_str()) {
                                    Some("start") => {
                                        if let Some(q) = val.get("quality").and_then(|v| v.as_str()) {
                                            tier = parse_quality_tier(q);
                                        }
                                        is_listening = true;
                                        if let Some(entry) = self.listeners.write().get_mut(&id) {
                                            entry.listening = true;
                                        }
                                        if is_approved {
                                            audio_rx = Some(self.subscribe_tier(tier));
                                            let src = *self.source.read();
                                            let mute_laptop = self.mute_desktop_speakers.load(Ordering::Relaxed);
                                            if let Some(h) = self.hooks.read().clone() {
                                                if !h.is_web_capturing() {
                                                    if let Err(e) = h.start_web_capture(src, mute_laptop) {
                                                        warn!("Failed to start QR Web capture: {e}");
                                                    }
                                                }
                                            }
                                        }
                                        self.notify_changed();
                                    }
                                    Some("quality") => {
                                        let next_tier = val
                                            .get("mode")
                                            .and_then(|v| v.as_str())
                                            .map(parse_quality_tier)
                                            .unwrap_or(WebQualityTier::Balanced);
                                        if next_tier != tier {
                                            tier = next_tier;
                                            if is_listening && is_approved {
                                                audio_rx = Some(self.subscribe_tier(tier));
                                            }
                                        }
                                    }
                                    Some("stop") => {
                                        is_listening = false;
                                        audio_rx = None;
                                        if let Some(entry) = self.listeners.write().get_mut(&id) {
                                            entry.listening = false;
                                        }
                                        self.stop_capture_if_idle();
                                        self.notify_changed();
                                    }
                                    Some("ping") => {
                                        let pong = serde_json::json!({
                                            "type": "pong",
                                            "t": val.get("t").cloned().unwrap_or(serde_json::Value::Null),
                                            "streaming": is_listening && is_approved,
                                            "approved": is_approved,
                                            "source": self.source.read().as_wire_str(),
                                            "paused": self.paused.load(Ordering::Relaxed),
                                            "mute_desktop": self.mute_desktop_speakers.load(Ordering::Relaxed),
                                            "listeners": self.listeners.read().len(),
                                        }).to_string();
                                        if ws.send(Message::Text(pong.into())).await.is_err() {
                                            break;
                                        }
                                    }
                                    _ => {}
                                }
                            }
                        }
                        Some(Ok(Message::Ping(p))) => {
                            if ws.send(Message::Pong(p)).await.is_err() {
                                break;
                            }
                        }
                        Some(Ok(Message::Close(_))) | None => break,
                        Some(Err(_)) => break,
                        _ => {}
                    }
                }
            }
        }

        self.remove_listener(id);
        info!("E2EE QR listener #{id} disconnected ({label})");
    }

    fn remove_listener(&self, id: u64) {
        self.listeners.write().remove(&id);
        self.stop_capture_if_idle();
        self.notify_changed();
    }

    fn stop_capture_if_idle(&self) {
        if self.active_listener_count() == 0 {
            if let Some(h) = self.hooks.read().as_ref() {
                h.stop_web_capture();
            }
        }
    }
}

fn parse_quality_tier(q: &str) -> WebQualityTier {
    match q {
        "hd" => WebQualityTier::Hd,
        "smooth" => WebQualityTier::Smooth,
        _ => WebQualityTier::Balanced,
    }
}

pub fn try_focus_existing_instance(port: u16, secret: &str) -> bool {
    use std::io::{Read, Write};
    use std::net::TcpStream as StdTcpStream;
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let Ok(mut stream) = StdTcpStream::connect_timeout(&addr, Duration::from_millis(250)) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_millis(300)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(300)));
    let req = format!(
        "POST /api/focus HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nX-WaveLink-Focus: {secret}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    );
    if stream.write_all(req.as_bytes()).is_err() {
        return false;
    }
    let mut resp = [0u8; 64];
    match stream.read(&mut resp) {
        Ok(n) if n > 0 => String::from_utf8_lossy(&resp[..n]).starts_with("HTTP/1.1 200"),
        _ => false,
    }
}

pub fn generate_local_secret() -> String {
    let mut bytes = [0u8; 16];
    OsRng.fill_bytes(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}

fn generate_access_code() -> String {
    let mut bytes = [0u8; 4];
    OsRng.fill_bytes(&mut bytes);
    let val = u32::from_le_bytes(bytes) % 1_000_000;
    format!("{val:06}")
}

fn generate_4digit_code() -> String {
    let mut bytes = [0u8; 4];
    OsRng.fill_bytes(&mut bytes);
    let val = u32::from_le_bytes(bytes) % 10_000;
    format!("{val:04}")
}

fn constant_time_eq_str(a: &str, b: &str) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.as_bytes().ct_eq(b.as_bytes()).into()
}

fn compute_ws_accept(ws_key: &str) -> String {
    let mut hasher = Sha1::new();
    hasher.update(ws_key.trim().as_bytes());
    hasher.update(WS_MAGIC_GUID.as_bytes());
    B64_STD.encode(hasher.finalize())
}

fn render_qr_svg(content: &str) -> Option<String> {
    let code = QrCode::new(content.as_bytes()).ok()?;
    Some(
        code.render::<svg::Color>()
            .min_dimensions(220, 220)
            .quiet_zone(true)
            .dark_color(svg::Color("#0b0b12"))
            .light_color(svg::Color("#ffffff"))
            .build(),
    )
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}

fn extract_query_param(query: &str, key: &str) -> Option<String> {
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            if k == key {
                return Some(percent_decode(v));
            }
        }
    }
    None
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex_str) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(val) = u8::from_str_radix(hex_str, 16) {
                    out.push(val);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn describe_user_agent(ua: &str) -> String {
    let os = if ua.contains("iPhone") {
        "iPhone"
    } else if ua.contains("iPad") {
        "iPad"
    } else if ua.contains("Android") {
        "Android"
    } else if ua.contains("Windows") {
        "Windows"
    } else if ua.contains("Macintosh") {
        "Mac"
    } else if ua.contains("Linux") {
        "Linux"
    } else {
        "Phone"
    };
    let browser = if ua.contains("Edg") {
        "Edge"
    } else if ua.contains("Firefox") || ua.contains("FxiOS") {
        "Firefox"
    } else if ua.contains("SamsungBrowser") {
        "Samsung Internet"
    } else if ua.contains("Chrome") || ua.contains("CriOS") {
        "Chrome"
    } else if ua.contains("Safari") {
        "Safari"
    } else {
        "Browser"
    };
    format!("{os} • {browser}")
}

async fn write_http_response(
    stream: &mut TcpStream,
    status: &str,
    content_type: &str,
    body: &[u8],
) -> std::io::Result<()> {
    let header = format!(
        "HTTP/1.1 {status}\r\n\
         Content-Type: {content_type}\r\n\
         Content-Length: {}\r\n\
         Cache-Control: no-store\r\n\
         X-Content-Type-Options: nosniff\r\n\
         X-Frame-Options: DENY\r\n\
         Referrer-Policy: no-referrer\r\n\
         Content-Security-Policy: default-src 'self'; script-src 'self' 'unsafe-inline'; style-src 'self' 'unsafe-inline'; connect-src 'self' ws: wss:; img-src 'self' data:; media-src 'self' data: blob:; frame-ancestors 'none'\r\n\
         Connection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(header.as_bytes()).await?;
    stream.write_all(body).await?;
    stream.flush().await
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    struct DummyHooks {
        capturing: AtomicBool,
        last_mute_laptop: AtomicBool,
    }
    impl DummyHooks {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                capturing: AtomicBool::new(false),
                last_mute_laptop: AtomicBool::new(false),
            })
        }
    }
    impl WebBridgeHooks for DummyHooks {
        fn device_name(&self) -> String {
            "Test-PC".into()
        }
        fn available_lan_ips(&self) -> Vec<String> {
            vec!["127.0.0.1".into()]
        }
        fn start_web_capture(
            &self,
            _source: WebAudioSource,
            mute_desktop_speakers: bool,
        ) -> Result<(), String> {
            self.last_mute_laptop
                .store(mute_desktop_speakers, Ordering::SeqCst);
            self.capturing.store(true, Ordering::SeqCst);
            Ok(())
        }
        fn stop_web_capture(&self) {
            self.capturing.store(false, Ordering::SeqCst);
        }
        fn is_web_capturing(&self) -> bool {
            self.capturing.load(Ordering::SeqCst)
        }
        fn on_web_bridge_changed(&self) {}
        fn focus_main_window(&self) {}
    }

    fn decode_wla2_test_helper(pkt: &[u8]) -> (u32, u8, Vec<f32>) {
        assert_eq!(&pkt[0..4], b"WLA2");
        let sr = u32::from_le_bytes(pkt[8..12].try_into().unwrap());
        let ch = pkt[12];
        assert_eq!(pkt[13], 2);
        let frames = u16::from_le_bytes(pkt[14..16].try_into().unwrap()) as usize;
        let mut pred_l = i16::from_le_bytes(pkt[16..18].try_into().unwrap()) as i32;
        let mut idx_l = pkt[18] as i32;
        let mut pred_r = i16::from_le_bytes(pkt[20..22].try_into().unwrap()) as i32;
        let mut idx_r = pkt[22] as i32;

        let decode_nib = |pred: &mut i32, idx: &mut i32, nib: u8| -> f32 {
            let step = IMA_STEP_TABLE[*idx as usize];
            let mut diff = step >> 3;
            if (nib & 1) != 0 {
                diff += step >> 2;
            }
            if (nib & 2) != 0 {
                diff += step >> 1;
            }
            if (nib & 4) != 0 {
                diff += step;
            }
            if (nib & 8) != 0 {
                *pred = (*pred - diff).clamp(-32768, 32767);
            } else {
                *pred = (*pred + diff).clamp(-32768, 32767);
            }
            *idx = (*idx + IMA_INDEX_TABLE[(nib & 0x0F) as usize]).clamp(0, 88);
            *pred as f32 / 32768.0
        };

        let mut out = Vec::with_capacity(frames * ch as usize);
        out.push(pred_l as f32 / 32768.0);
        if ch == 2 {
            out.push(pred_r as f32 / 32768.0);
            for &b in &pkt[24..24 + frames - 1] {
                out.push(decode_nib(&mut pred_l, &mut idx_l, b & 0x0F));
                out.push(decode_nib(&mut pred_r, &mut idx_r, (b >> 4) & 0x0F));
            }
        }
        (sr, ch, out)
    }

    #[test]
    fn ima_adpcm_stereo_sine_roundtrip_high_snr() {
        let frames = 960usize;
        let mut pcm = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let t = i as f32 / 48000.0;
            pcm.push((2.0 * std::f32::consts::PI * 440.0 * t).sin() * 0.6);
            pcm.push((2.0 * std::f32::consts::PI * 880.0 * t).sin() * 0.5);
        }
        let mut sl = ImaChannelState::default();
        let mut sr = ImaChannelState::default();
        let pkt1 = encode_wla2_adpcm(1, 48_000, 2, &pcm, &mut sl, &mut sr).unwrap();
        assert_eq!(pkt1.len(), 24 + 959);
        assert!(pkt1.len() < 1024);

        let pkt2 = encode_wla2_adpcm(2, 48_000, 2, &pcm, &mut sl, &mut sr).unwrap();
        let (rate, ch, decoded) = decode_wla2_test_helper(&pkt2);
        assert_eq!(rate, 48_000);
        assert_eq!(ch, 2);
        assert_eq!(decoded.len(), pcm.len());

        let sig_pow: f64 = pcm.iter().map(|&x| (x as f64).powi(2)).sum();
        let err_pow: f64 = pcm
            .iter()
            .zip(decoded.iter())
            .map(|(&a, &b)| ((a - b) as f64).powi(2))
            .sum();
        let snr_db = 10.0 * (sig_pow / err_pow.max(1e-12)).log10();
        assert!(snr_db > 33.0, "Steady-state IMA-ADPCM SNR too low: {snr_db:.1} dB");
    }

    #[tokio::test]
    async fn web_bridge_e2ee_chacha20poly1305_auth_and_approval() {
        let bridge = WebBridge::new();
        let hooks = DummyHooks::new();
        let port = bridge.start(0, hooks.clone()).await.expect("start bridge");

        let status = bridge.status();
        assert!(status.running);
        assert!(status.e2e_encrypted);
        assert!(status.mute_desktop_speakers);
        assert!(status.qr_svg.as_deref().unwrap_or("").contains("<svg"));
        let url = status.primary_url.expect("primary_url");
        // Verify zero-leak fragment format `/#k=`
        let key_b64 = url.split("/#k=").nth(1).expect("fragment key in url").to_string();
        let master_bytes: [u8; 32] = URL_SAFE_NO_PAD
            .decode(&key_b64)
            .unwrap()
            .try_into()
            .unwrap();
        let derived = DerivedSessionCrypto::from_master_bytes(&master_bytes);

        // 1. Unauthorized WebSocket attempt must be rejected with 401
        let mut bad_sock = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let bad_req = format!(
            "GET /ws?t=wrongtoken HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
        );
        bad_sock.write_all(bad_req.as_bytes()).await.unwrap();
        let mut resp_buf = [0u8; 256];
        let n = bad_sock.read(&mut resp_buf).await.unwrap();
        assert!(String::from_utf8_lossy(&resp_buf[..n]).starts_with("HTTP/1.1 401"));

        // 2. Valid 6-digit access code unlock returns master key
        let mut unlock_sock = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let body = format!(r#"{{"code":"{}"}}"#, status.access_code);
        let unlock_req = format!(
            "POST /api/unlock HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
            body.len(),
            body
        );
        unlock_sock.write_all(unlock_req.as_bytes()).await.unwrap();
        let mut unlock_buf = Vec::new();
        unlock_sock.read_to_end(&mut unlock_buf).await.unwrap();
        let unlock_str = String::from_utf8_lossy(&unlock_buf);
        assert!(unlock_str.contains("200 OK") && unlock_str.contains(&key_b64));

        // 3. Valid E2EE WebSocket upgrade streams ChaCha20-Poly1305 encrypted WLE3 frames
        let mut ok_sock = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let ok_req = format!(
            "GET /ws?t={} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUser-Agent: Mozilla/5.0 (iPhone) Safari\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n",
            derived.auth_token
        );
        ok_sock.write_all(ok_req.as_bytes()).await.unwrap();
        let mut hdr = Vec::with_capacity(256);
        let mut b = [0u8; 1];
        while !hdr.ends_with(b"\r\n\r\n") {
            ok_sock.read_exact(&mut b).await.unwrap();
            hdr.push(b[0]);
            assert!(hdr.len() < 4096);
        }
        assert!(String::from_utf8_lossy(&hdr).starts_with("HTTP/1.1 101"));

        let mut ws = WebSocketStream::from_raw_socket(ok_sock, Role::Client, None).await;
        let hello = tokio::time::timeout(Duration::from_secs(2), ws.next())
            .await
            .expect("hello timeout")
            .unwrap()
            .unwrap();
        assert!(hello.to_text().unwrap().contains("chacha20poly1305"));

        // Enforce max_listeners=1: a second phone must be rejected with 429!
        let mut extra_sock = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        extra_sock.write_all(ok_req.as_bytes()).await.unwrap();
        let mut extra_resp = [0u8; 256];
        let en = extra_sock.read(&mut extra_resp).await.unwrap();
        assert!(String::from_utf8_lossy(&extra_resp[..en]).starts_with("HTTP/1.1 429"));

        // Start HD stream -> verifies Phone-Only mute_desktop_speakers=true and E2EE decryption!
        ws.send(Message::Text(r#"{"type":"start","quality":"hd"}"#.into()))
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(60)).await;
        assert!(hooks.is_web_capturing());
        assert!(hooks.last_mute_laptop.load(Ordering::SeqCst));

        let pcm = vec![0.5f32, -0.5f32, 0.25f32, -0.25f32, 0.1f32, -0.1f32];
        bridge.push_pcm_frame(48_000, 2, &pcm);
        let frame_msg = tokio::time::timeout(Duration::from_secs(2), ws.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        let enc_bytes = frame_msg.into_data();
        assert_eq!(&enc_bytes[0..4], b"WLE3");
        let counter = u64::from_le_bytes(enc_bytes[4..12].try_into().unwrap());
        assert!(counter >= 1);

        // Decrypt with derived ChaCha20-Poly1305 key and verify inner WLA2 plaintext!
        let cipher = ChaCha20Poly1305::new((&derived.aead_key).into());
        let mut nonce_b = [0u8; 12];
        nonce_b[4..12].copy_from_slice(&counter.to_le_bytes());
        let plain = cipher
            .decrypt(
                Nonce::from_slice(&nonce_b),
                Payload {
                    msg: &enc_bytes[12..],
                    aad: &enc_bytes[0..12],
                },
            )
            .expect("ChaCha20-Poly1305 decrypt must succeed");
        assert_eq!(&plain[0..4], b"WLA2");
        assert_eq!(u32::from_le_bytes(plain[8..12].try_into().unwrap()), 48_000);
        assert_eq!(plain[12], 2);
        assert_eq!(u16::from_le_bytes(plain[14..16].try_into().unwrap()), 3);

        // Rotate key -> kicks listener and auto-stops capture
        bridge.rotate_credentials();
        tokio::time::sleep(Duration::from_millis(60)).await;
        assert!(!hooks.is_web_capturing());
        bridge.shutdown();
    }
}
