//! Embedded LAN QR Direct Web Bridge — lets ANY phone (Android or iPhone/iOS) listen to
//! real-time desktop audio directly in the mobile browser by scanning a QR code, with zero
//! phone app installation required.
//!
//! Streaming & latency optimizations (v0.2.1):
//! - Dual-tier self-contained 4-bit IMA-ADPCM (`WLA2`) encoding:
//!     * Smooth (default): 24 kHz Stereo ADPCM, 40ms frames = 983 bytes/pkt (25 pkt/s, ~196 kbps)
//!       — fits inside a SINGLE unfragmented Wi-Fi/TCP MTU packet!
//!     * HD:               48 kHz Stereo ADPCM, 20ms frames = 983 bytes/pkt (50 pkt/s, ~393 kbps)
//!       — 4x smaller than raw PCM16, also fits inside a SINGLE MTU packet!
//! - Per-packet predictor state header so skipped/dropped frames never desync or distort audio.
//! - Tight 32 KB `SO_SNDBUF` + `TCP_NODELAY` prevents kernel TCP bufferbloat on Wi-Fi stalls.
//! - Server-side stale-frame shedding (`audio_rx.len() > 2`) prevents multi-second lag buildup.
//! - Cached offline SVG QR rendering (only regenerated when URL changes — zero idle CPU waste).
//! - Local single-instance focus endpoint (`POST /api/focus`) so relaunching focuses existing window.
//!
//! Security properties:
//! - Random 128-bit `OsRng` access token embedded in QR URL + 6-digit backup unlock code.
//! - Constant-time token/code verification (`subtle::ConstantTimeEq`).
//! - Per-IP authentication rate limiting (12 failures / 60 seconds).
//! - Instant token rotation + per-listener disconnect ("kick") from Desktop UI.

use base64::engine::general_purpose::{STANDARD as B64_STD, URL_SAFE_NO_PAD};
use base64::Engine;
use futures_util::{SinkExt, StreamExt};
use parking_lot::{Mutex, RwLock};
use qrcode::render::svg;
use qrcode::QrCode;
use rand::rngs::OsRng;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use socket2::SockRef;
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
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
const RATE_LIMIT_MAX_FAILURES: u32 = 12;
const RATE_LIMIT_WINDOW_SECS: u64 = 60;
/// Keep kernel TCP send buffer small so a Wi-Fi stall cannot accumulate seconds of stale audio.
const WS_TCP_SEND_BUF_BYTES: usize = 32 * 1024;

const WEB_PLAYER_HTML: &str = include_str!("web_player.html");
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

/// Encodes interleaved f32 PCM samples into a self-contained `WLA2` IMA-ADPCM packet.
///
/// Binary layout (24-byte header + packed nibbles):
/// - `[0..4]`   `b"WLA2"`
/// - `[4..8]`   `seq: u32 LE`
/// - `[8..12]`  `sample_rate: u32 LE`
/// - `[12]`     `channels: u8` (`1` or `2`)
/// - `[13]`     `codec: u8` (`2` = IMA-ADPCM 4-bit)
/// - `[14..16]` `frames_per_channel: u16 LE`
/// - `[16..18]` `init_pred_l: i16 LE` (exact sample 0 of L)
/// - `[18]`     `init_idx_l: u8`
/// - `[19]`     `0u8`
/// - `[20..22]` `init_pred_r: i16 LE` (exact sample 0 of R, or 0 if mono)
/// - `[22]`     `init_idx_r: u8`
/// - `[23]`     `0u8`
/// - `[24..]`   For stereo: 1 byte per remaining frame (`low nibble = L`, `high nibble = R`).
///              For mono: 2 samples per byte (`low nibble = even`, `high nibble = odd`).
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

    // Anchor packet start to the exact first PCM sample so EVERY packet is independently decodable!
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
    /// 24 kHz Stereo IMA-ADPCM, 40ms frames (~196 kbps, 25 pkt/s, 983 B/pkt) — rock-solid on any Wi-Fi
    Smooth,
    /// 48 kHz Stereo IMA-ADPCM, 20ms frames (~393 kbps, 50 pkt/s, 983 B/pkt) — full-band HD
    Hd,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebListenerInfo {
    pub id: u64,
    pub label: String,
    pub ip: String,
    pub listening: bool,
    pub connected_secs: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebBridgeStatus {
    pub enabled: bool,
    pub running: bool,
    pub port: u16,
    pub source: WebAudioSource,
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

struct ListenerHandle {
    id: u64,
    label: String,
    ip: String,
    connected_at: Instant,
    listening: bool,
    kick_tx: watch::Sender<Option<u16>>,
}

struct EncoderState {
    hd_l: ImaChannelState,
    hd_r: ImaChannelState,
    smooth_l: ImaChannelState,
    smooth_r: ImaChannelState,
    /// Coalesces two 20ms downsampled chunks into one 40ms 983-byte Smooth frame (25 pkt/s).
    smooth_accum: Vec<f32>,
    smooth_rate: u32,
    smooth_channels: u8,
}

impl Default for EncoderState {
    fn default() -> Self {
        Self {
            hd_l: ImaChannelState::default(),
            hd_r: ImaChannelState::default(),
            smooth_l: ImaChannelState::default(),
            smooth_r: ImaChannelState::default(),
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
    fn start_web_capture(&self, source: WebAudioSource) -> Result<(), String>;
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
    paused: AtomicBool,
    volume: RwLock<f32>,
    muted: AtomicBool,
    selected_ip: RwLock<Option<String>>,
    token: RwLock<String>,
    access_code: RwLock<String>,
    local_focus_secret: RwLock<Option<String>>,
    qr_cache: Mutex<Option<(String, String)>>,
    next_listener_id: AtomicU64,
    listeners: RwLock<HashMap<u64, ListenerHandle>>,
    hd_tx: broadcast::Sender<Arc<Vec<u8>>>,
    smooth_tx: broadcast::Sender<Arc<Vec<u8>>>,
    hd_seq: AtomicU32,
    smooth_seq: AtomicU32,
    encoder: Mutex<EncoderState>,
    rate_limiter: Mutex<HashMap<IpAddr, (u32, Instant)>>,
    shutdown_tx: watch::Sender<bool>,
    hooks: RwLock<Option<Arc<dyn WebBridgeHooks>>>,
}

impl WebBridge {
    pub fn new() -> Arc<Self> {
        // Tight broadcast capacity (16 packets) prevents stale audio accumulation
        let (hd_tx, _) = broadcast::channel(16);
        let (smooth_tx, _) = broadcast::channel(16);
        let (shutdown_tx, _) = watch::channel(false);
        Arc::new(Self {
            port: RwLock::new(DEFAULT_WEB_BRIDGE_PORT),
            running: AtomicBool::new(false),
            enabled: AtomicBool::new(true),
            source: RwLock::new(WebAudioSource::SystemAudio),
            paused: AtomicBool::new(false),
            volume: RwLock::new(1.0),
            muted: AtomicBool::new(false),
            selected_ip: RwLock::new(None),
            token: RwLock::new(generate_token()),
            access_code: RwLock::new(generate_access_code()),
            local_focus_secret: RwLock::new(None),
            qr_cache: Mutex::new(None),
            next_listener_id: AtomicU64::new(1),
            listeners: RwLock::new(HashMap::new()),
            hd_tx,
            smooth_tx,
            hd_seq: AtomicU32::new(1),
            smooth_seq: AtomicU32::new(1),
            encoder: Mutex::new(EncoderState::default()),
            rate_limiter: Mutex::new(HashMap::new()),
            shutdown_tx,
            hooks: RwLock::new(None),
        })
    }

    pub fn set_local_focus_secret(&self, secret: String) {
        *self.local_focus_secret.write() = Some(secret);
    }

    /// Starts the local HTTP + WebSocket server on `preferred_port` (falling back to ephemeral).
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
        info!("WaveLink QR Direct Web Receiver listening on http://0.0.0.0:{actual_port}");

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

    /// Encodes a captured PCM f32 frame into self-contained `WLA2` IMA-ADPCM packets for
    /// whichever quality tier(s) currently have active listeners.
    pub fn push_pcm_frame(&self, sample_rate: u32, channels: u8, samples_f32: &[f32]) {
        let want_hd = self.hd_tx.receiver_count() > 0;
        let want_smooth = self.smooth_tx.receiver_count() > 0;
        if (!want_hd && !want_smooth) || samples_f32.is_empty() || channels == 0 || channels > 2 {
            return;
        }

        let mut enc = self.encoder.lock();

        if want_hd {
            let seq = self.hd_seq.fetch_add(1, Ordering::Relaxed);
            let EncoderState {
                ref mut hd_l,
                ref mut hd_r,
                ..
            } = *enc;
            if let Some(pkt) =
                encode_wla2_adpcm(seq, sample_rate, channels, samples_f32, hd_l, hd_r)
            {
                let _ = self.hd_tx.send(Arc::new(pkt));
            }
        }

        if want_smooth {
            let ch = channels as usize;
            // 2:1 box-filter anti-alias decimation when sample_rate >= 44100 (e.g. 48kHz -> 24kHz)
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
                let in_frames = samples_f32.len() / ch;
                let pairs = in_frames / 2;
                enc.smooth_accum.reserve(pairs * ch);
                if ch == 2 {
                    for p in 0..pairs {
                        let i0 = (p * 2) * 2;
                        let i1 = i0 + 2;
                        enc.smooth_accum
                            .push((samples_f32[i0] + samples_f32[i1]) * 0.5);
                        enc.smooth_accum
                            .push((samples_f32[i0 + 1] + samples_f32[i1 + 1]) * 0.5);
                    }
                } else {
                    for p in 0..pairs {
                        let i0 = p * 2;
                        enc.smooth_accum
                            .push((samples_f32[i0] + samples_f32[i0 + 1]) * 0.5);
                    }
                }
            } else {
                enc.smooth_accum.extend_from_slice(samples_f32);
            }

            // Emit 40ms packets (960 frames @ 24kHz stereo = 983 bytes total -> 1 single Wi-Fi MTU!)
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
                if let Some(pkt) =
                    encode_wla2_adpcm(seq, target_rate, channels, &chunk, smooth_l, smooth_r)
                {
                    let _ = self.smooth_tx.send(Arc::new(pkt));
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
        if self.active_listener_count() > 0 {
            if let Some(h) = self.hooks.read().clone() {
                h.start_web_capture(source)?;
            }
        }
        self.notify_changed();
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

    /// Rotates the QR access token & 6-digit code and immediately kicks existing web listeners.
    pub fn rotate_credentials(&self) {
        *self.token.write() = generate_token();
        *self.access_code.write() = generate_access_code();
        *self.qr_cache.lock() = None;
        self.disconnect_all_listeners(4001);
        if let Some(h) = self.hooks.read().as_ref() {
            h.stop_web_capture();
        }
        info!("Rotated WaveLink QR Direct Web access token and 6-digit code");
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
            .filter(|l| l.listening)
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
        let paused = self.paused.load(Ordering::Relaxed);
        let volume = *self.volume.read();
        let muted = self.muted.load(Ordering::Relaxed);
        let token = self.token.read().clone();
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

        let (primary_url, display_url, qr_svg) = if enabled && running {
            if let Some(ref ip) = chosen_ip {
                let full_url = format!("http://{ip}:{port}/?t={token}");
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
                connected_secs: l.connected_at.elapsed().as_secs(),
            })
            .collect();
        listeners.sort_by_key(|l| l.id);

        WebBridgeStatus {
            enabled,
            running,
            port,
            source,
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

    fn verify_token(&self, candidate: &str) -> bool {
        let expected = self.token.read();
        constant_time_eq_str(&expected, candidate)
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
                        let tok = self.token.read().clone();
                        let resp = serde_json::json!({ "ok": true, "token": tok }).to_string();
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
                if !self.verify_token(&candidate_tok) {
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
        let (kick_tx, mut kick_rx) = watch::channel::<Option<u16>>(None);
        {
            self.listeners.write().insert(
                id,
                ListenerHandle {
                    id,
                    label: label.clone(),
                    ip: remote.ip().to_string(),
                    connected_at: Instant::now(),
                    listening: false,
                    kick_tx,
                },
            );
        }
        info!("QR Web listener #{id} connected: {label} ({})", remote.ip());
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
            "listeners": self.listeners.read().len(),
        })
        .to_string();
        if ws.send(Message::Text(hello.into())).await.is_err() {
            self.remove_listener(id);
            return;
        }

        let mut tier = WebQualityTier::Smooth;
        let mut audio_rx: Option<broadcast::Receiver<Arc<Vec<u8>>>> = None;
        let mut is_listening = false;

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
                pkt = async {
                    match audio_rx.as_mut() {
                        Some(rx) => rx.recv().await,
                        None => std::future::pending().await,
                    }
                }, if is_listening => {
                    match pkt {
                        Ok(mut latest) => {
                            // Anti-lag shedding: if TCP stalled and multiple frames piled up,
                            // skip stale intermediate frames so latency NEVER snowballs!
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
                        Err(broadcast::error::RecvError::Lagged(_)) => {
                            // Drop stale frames cleanly so live latency stays low
                        }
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
                                            tier = if q == "hd" {
                                                WebQualityTier::Hd
                                            } else {
                                                WebQualityTier::Smooth
                                            };
                                        }
                                        is_listening = true;
                                        if let Some(entry) = self.listeners.write().get_mut(&id) {
                                            entry.listening = true;
                                        }
                                        audio_rx = Some(self.subscribe_tier(tier));
                                        let src = *self.source.read();
                                        let hooks = self.hooks.read().clone();
                                        if let Some(h) = hooks {
                                            if !h.is_web_capturing() {
                                                if let Err(e) = h.start_web_capture(src) {
                                                    warn!("Failed to start QR Web capture: {e}");
                                                }
                                            }
                                        }
                                        self.notify_changed();
                                    }
                                    Some("quality") => {
                                        let next_tier = match val.get("mode").and_then(|v| v.as_str()) {
                                            Some("hd") => WebQualityTier::Hd,
                                            _ => WebQualityTier::Smooth,
                                        };
                                        if next_tier != tier {
                                            tier = next_tier;
                                            if is_listening {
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
                                            "streaming": is_listening,
                                            "source": self.source.read().as_wire_str(),
                                            "paused": self.paused.load(Ordering::Relaxed),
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
        info!("QR Web listener #{id} disconnected ({label})");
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

/// Attempts to focus an already-running local WaveLink Desktop instance using its local secret.
/// Returns `true` if an existing instance responded `200 OK` (meaning this new process should exit).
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
    generate_token()
}

fn generate_token() -> String {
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
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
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
    }
    impl DummyHooks {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                capturing: AtomicBool::new(false),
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
        fn start_web_capture(&self, _source: WebAudioSource) -> Result<(), String> {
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
            if (nib & 1) != 0 { diff += step >> 2; }
            if (nib & 2) != 0 { diff += step >> 1; }
            if (nib & 4) != 0 { diff += step; }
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
        // Packet 1 adapts step_index from cold start; Packet 2 verifies steady-state SNR.
        let pkt1 = encode_wla2_adpcm(1, 48_000, 2, &pcm, &mut sl, &mut sr).unwrap();
        assert_eq!(pkt1.len(), 24 + 959);
        assert!(pkt1.len() < 1024);

        let pkt2 = encode_wla2_adpcm(2, 48_000, 2, &pcm, &mut sl, &mut sr).unwrap();
        let (rate, ch, decoded) = decode_wla2_test_helper(&pkt2);
        assert_eq!(rate, 48_000);
        assert_eq!(ch, 2);
        assert_eq!(decoded.len(), pcm.len());

        // Steady-state IMA-ADPCM SNR on 440/880 Hz stereo sine exceeds 33 dB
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
    async fn web_bridge_auth_qr_and_audio_stream() {
        let bridge = WebBridge::new();
        let hooks = DummyHooks::new();
        let port = bridge.start(0, hooks.clone()).await.expect("start bridge");

        let status = bridge.status();
        assert!(status.running);
        assert!(status.qr_svg.as_deref().unwrap_or("").contains("<svg"));
        let url = status.primary_url.expect("primary_url");
        let token = url.split("?t=").nth(1).expect("token in url").to_string();

        // 1. Unauthorized WebSocket attempt must be rejected with 401
        let mut bad_sock = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let bad_req = format!(
            "GET /ws?t=wrongtoken HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
        );
        bad_sock.write_all(bad_req.as_bytes()).await.unwrap();
        let mut resp_buf = [0u8; 256];
        let n = bad_sock.read(&mut resp_buf).await.unwrap();
        let resp = String::from_utf8_lossy(&resp_buf[..n]);
        assert!(resp.starts_with("HTTP/1.1 401"), "expected 401, got {resp}");

        // 2. Valid 6-digit access code unlock must return valid token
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
        assert!(unlock_str.contains("200 OK") && unlock_str.contains(&token));

        // 3. Valid WebSocket upgrade receives hello, starts capture, and streams compressed WLA2 frames
        let mut ok_sock = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let ok_req = format!(
            "GET /ws?t={token} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUser-Agent: Mozilla/5.0 (iPhone) Safari\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
        );
        ok_sock.write_all(ok_req.as_bytes()).await.unwrap();
        let mut hdr = Vec::with_capacity(256);
        let mut b = [0u8; 1];
        while !hdr.ends_with(b"\r\n\r\n") {
            ok_sock.read_exact(&mut b).await.unwrap();
            hdr.push(b[0]);
            assert!(hdr.len() < 4096, "HTTP 101 header too large");
        }
        assert!(String::from_utf8_lossy(&hdr).starts_with("HTTP/1.1 101"));

        let mut ws = WebSocketStream::from_raw_socket(ok_sock, Role::Client, None).await;
        let hello = tokio::time::timeout(Duration::from_secs(2), ws.next())
            .await
            .expect("hello timeout")
            .unwrap()
            .unwrap();
        assert!(hello.to_text().unwrap().contains("Test-PC"));

        // Send start in HD mode -> capture starts and delivers 48kHz WLA2 ADPCM frame
        ws.send(Message::Text(r#"{"type":"start","quality":"hd"}"#.into()))
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(60)).await;
        assert!(hooks.is_web_capturing());
        assert_eq!(bridge.active_listener_count(), 1);

        let pcm = vec![0.5f32, -0.5f32, 0.25f32, -0.25f32, 0.1f32, -0.1f32];
        bridge.push_pcm_frame(48_000, 2, &pcm);
        let frame_msg = tokio::time::timeout(Duration::from_secs(2), ws.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        let data = frame_msg.into_data();
        assert_eq!(&data[0..4], b"WLA2");
        assert_eq!(u32::from_le_bytes(data[8..12].try_into().unwrap()), 48_000);
        assert_eq!(data[12], 2);
        assert_eq!(data[13], 2); // IMA-ADPCM
        assert_eq!(u16::from_le_bytes(data[14..16].try_into().unwrap()), 3);
        assert_eq!(data.len(), 24 + 2);

        // Rotate token -> listener is revoked and capture auto-stops
        bridge.rotate_credentials();
        tokio::time::sleep(Duration::from_millis(60)).await;
        assert!(!hooks.is_web_capturing());
        bridge.shutdown();
    }
}
