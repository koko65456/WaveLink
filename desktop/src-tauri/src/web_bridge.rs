//! Embedded LAN QR Direct Web Bridge — lets ANY phone (Android or iPhone/iOS) listen to
//! real-time desktop audio directly in the mobile browser by scanning a QR code, with zero
//! phone app installation required.
//!
//! Security properties:
//! - Random 128-bit `OsRng` access token embedded in QR URL + 6-digit backup unlock code
//! - Constant-time token/code verification (`subtle::ConstantTimeEq`)
//! - Per-IP authentication rate limiting (12 failures / 60 seconds)
//! - Instant token rotation + per-listener disconnect ("kick") from Desktop UI
//! - 100% offline local LAN operation (SVG QR rendered locally in Rust, zero external CDNs).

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

const WEB_PLAYER_HTML: &str = include_str!("web_player.html");
const FAVICON_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64"><defs><linearGradient id="g" x1="0" y1="0" x2="1" y2="1"><stop offset="0%" stop-color="#6d28d9"/><stop offset="100%" stop-color="#a78bfa"/></linearGradient></defs><rect width="64" height="64" rx="16" fill="url(#g)"/><g stroke="#fff" stroke-width="5" stroke-linecap="round"><line x1="14" y1="32" x2="14" y2="32"/><line x1="23" y1="22" x2="23" y2="42"/><line x1="32" y1="14" x2="32" y2="50"/><line x1="41" y1="22" x2="41" y2="42"/><line x1="50" y1="32" x2="50" y2="32"/></g></svg>"##;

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

/// Callback interface connecting the Web Bridge to DesktopController's AudioEngine & UI notifier.
pub trait WebBridgeHooks: Send + Sync {
    fn device_name(&self) -> String;
    fn available_lan_ips(&self) -> Vec<String>;
    fn start_web_capture(&self, source: WebAudioSource) -> Result<(), String>;
    fn stop_web_capture(&self);
    fn is_web_capturing(&self) -> bool;
    fn on_web_bridge_changed(&self);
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
    next_listener_id: AtomicU64,
    listeners: RwLock<HashMap<u64, ListenerHandle>>,
    broadcast_tx: broadcast::Sender<Arc<Vec<u8>>>,
    frame_seq: AtomicU32,
    rate_limiter: Mutex<HashMap<IpAddr, (u32, Instant)>>,
    shutdown_tx: watch::Sender<bool>,
    hooks: RwLock<Option<Arc<dyn WebBridgeHooks>>>,
}

impl WebBridge {
    pub fn new() -> Arc<Self> {
        let (broadcast_tx, _) = broadcast::channel(64);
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
            next_listener_id: AtomicU64::new(1),
            listeners: RwLock::new(HashMap::new()),
            broadcast_tx,
            frame_seq: AtomicU32::new(1),
            rate_limiter: Mutex::new(HashMap::new()),
            shutdown_tx,
            hooks: RwLock::new(None),
        })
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

    /// Encodes a captured PCM f32 frame into the `WLWB` binary WebSocket packet and broadcasts it.
    pub fn push_pcm_frame(&self, sample_rate: u32, channels: u8, samples_f32: &[f32]) {
        if self.broadcast_tx.receiver_count() == 0 || samples_f32.is_empty() || channels == 0 {
            return;
        }
        let frames_per_ch = samples_f32.len() / channels as usize;
        if frames_per_ch == 0 || frames_per_ch > u16::MAX as usize {
            return;
        }
        let seq = self.frame_seq.fetch_add(1, Ordering::Relaxed);
        let mut pkt = Vec::with_capacity(16 + samples_f32.len() * 2);
        pkt.extend_from_slice(b"WLWB");
        pkt.extend_from_slice(&seq.to_le_bytes());
        pkt.extend_from_slice(&sample_rate.to_le_bytes());
        pkt.push(channels);
        pkt.push(1u8); // format 1 = signed 16-bit LE PCM
        pkt.extend_from_slice(&(frames_per_ch as u16).to_le_bytes());
        for &s in samples_f32 {
            let clamped = s.clamp(-1.0, 1.0);
            let q = (clamped * 32767.0).round() as i16;
            pkt.extend_from_slice(&q.to_le_bytes());
        }
        let _ = self.broadcast_tx.send(Arc::new(pkt));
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
                let svg = render_qr_svg(&full_url);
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

        let mut audio_rx = self.broadcast_tx.subscribe();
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
                pkt = audio_rx.recv(), if is_listening => {
                    match pkt {
                        Ok(bytes) => {
                            if ws.send(Message::Binary((*bytes).clone().into())).await.is_err() {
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
                                        is_listening = true;
                                        if let Some(entry) = self.listeners.write().get_mut(&id) {
                                            entry.listening = true;
                                        }
                                        let src = *self.source.read();
                                        let hooks = self.hooks.read().clone();
                                        if let Some(h) = hooks {
                                            if !h.is_web_capturing() {
                                                if let Err(e) = h.start_web_capture(src) {
                                                    warn!("Failed to start QR Web capture: {e}");
                                                }
                                            }
                                        }
                                        // Re-subscribe cleanly so the client starts at the newest frame
                                        audio_rx = self.broadcast_tx.subscribe();
                                        self.notify_changed();
                                    }
                                    Some("stop") => {
                                        is_listening = false;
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

        // 3. Valid WebSocket upgrade receives hello, starts capture, and streams binary WLWB PCM
        let mut ok_sock = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let ok_req = format!(
            "GET /ws?t={token} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUser-Agent: Mozilla/5.0 (iPhone) Safari\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
        );
        ok_sock.write_all(ok_req.as_bytes()).await.unwrap();
        // Read strictly up to the HTTP/1.1 101 header terminator `\r\n\r\n` so we never
        // consume the immediately-following WebSocket `hello` frame on loopback.
        let mut hdr = Vec::with_capacity(256);
        let mut b = [0u8; 1];
        while !hdr.ends_with(b"\r\n\r\n") {
            ok_sock.read_exact(&mut b).await.unwrap();
            hdr.push(b[0]);
            assert!(hdr.len() < 4096, "HTTP 101 header too large");
        }
        assert!(String::from_utf8_lossy(&hdr).starts_with("HTTP/1.1 101"));

        let mut ws = WebSocketStream::from_raw_socket(ok_sock, Role::Client, None).await;
        // Read initial hello
        let hello = tokio::time::timeout(Duration::from_secs(2), ws.next())
            .await
            .expect("hello timeout")
            .unwrap()
            .unwrap();
        assert!(hello.to_text().unwrap().contains("Test-PC"));

        // Send start -> capture starts
        ws.send(Message::Text(r#"{"type":"start"}"#.into()))
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(60)).await;
        assert!(hooks.is_web_capturing());
        assert_eq!(bridge.active_listener_count(), 1);

        // Push real PCM frame and verify client receives valid WLWB binary frame
        let pcm = vec![0.5f32, -0.5f32, 0.25f32, -0.25f32];
        bridge.push_pcm_frame(48_000, 2, &pcm);
        let frame_msg = tokio::time::timeout(Duration::from_secs(2), ws.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        let data = frame_msg.into_data();
        assert_eq!(&data[0..4], b"WLWB");
        assert_eq!(u32::from_le_bytes(data[8..12].try_into().unwrap()), 48_000);
        assert_eq!(data[12], 2);
        assert_eq!(data[13], 1);
        assert_eq!(u16::from_le_bytes(data[14..16].try_into().unwrap()), 2);
        assert_eq!(data.len(), 16 + 8);

        // Rotate token -> listener is revoked and capture auto-stops
        bridge.rotate_credentials();
        tokio::time::sleep(Duration::from_millis(60)).await;
        assert!(!hooks.is_web_capturing());
        bridge.shutdown();
    }
}
