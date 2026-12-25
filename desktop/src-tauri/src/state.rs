//! Core Desktop backend orchestrating AutoDiscoveryService, authenticated TCP control server,
//! encrypted UDP audio transport, PipeWire AudioEngine, pairing prompts, and live state sync.

use crate::settings::DesktopSettings;
use crate::web_bridge::{
    WebAudioSource, WebBridge, WebBridgeHooks, WebBridgeStatus, DEFAULT_WEB_BRIDGE_PORT,
};
use parking_lot::{Mutex, RwLock};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};
use tokio::net::TcpListener;
use tokio::sync::{mpsc, oneshot};
use tracing::{error, info, warn};
use wavelink_audio::{
    AudioDeviceSnapshot, AudioEngine, AudioGainParams, AudioMetricsSnapshot, BufferedPacket,
};
use wavelink_network::discovery::network_monitor::NetworkStatusSnapshot;
use wavelink_network::sessions::{
    accept_control_handshake, EncryptedControlConnection, PairingApprovalCallback,
};
use wavelink_network::{
    AutoDiscoveryService, DeviceIdentity, DiscoveredDevice, LocalDiscoveryProfile,
    TrustedDevice, TrustedDeviceStore, UdpAudioTransport,
};
use wavelink_protocol::{
    AudioConfig, AudioConfigAckPayload, AudioConfigPayload, Capability, ControlUpdatePayload,
    DeviceAvailability, DisconnectPayload, HeartbeatPayload, MessageType, PingPayload, Platform,
    PongPayload, SessionStartAckPayload, SessionStartPayload, SessionStopPayload, StreamMode,
    WireErrorCode, AUDIO_FLAG_DISCONTINUITY, DEFAULT_CONTROL_PORT,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActiveSessionInfo {
    pub peer_device_id: String,
    pub peer_name: String,
    pub peer_platform: Platform,
    pub mode: Option<StreamMode>,
    pub streaming: bool,
    pub paused: bool,
    pub volume: f32,
    pub gain_db: f32,
    pub muted: bool,
    pub reverse_volume: f32,
    pub reverse_muted: bool,
    pub audio_config: AudioConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PendingPairingPrompt {
    pub session_id_hex: String,
    pub peer_device_id: String,
    pub peer_name: String,
    pub peer_platform: Platform,
    pub pairing_code: String,
    pub sas_code: String,
    pub expires_in_secs: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppOverviewSnapshot {
    pub device_id: String,
    pub device_name: String,
    pub fingerprint: String,
    pub control_port: u16,
    pub mdns_active: bool,
    pub network: NetworkStatusSnapshot,
    pub discovered_devices: Vec<DiscoveredDevice>,
    pub trusted_devices: Vec<TrustedDevice>,
    pub audio_devices: AudioDeviceSnapshot,
    pub active_session: Option<ActiveSessionInfo>,
    pub metrics: AudioMetricsSnapshot,
    pub pending_pairing: Option<PendingPairingPrompt>,
    pub web_bridge: WebBridgeStatus,
    pub settings: DesktopSettings,
}

/// Commands pushed from Tauri UI into the active TCP session loop.
#[derive(Debug)]
enum SessionCommand {
    StartStream { mode: StreamMode, config: AudioConfig },
    StopStream,
    SetPaused(bool),
    UpdateAudioConfig(AudioConfig),
    UpdatePrimaryControls { volume: f32, gain_db: f32, muted: bool },
    UpdateReverseControls { volume: f32, muted: bool },
    Disconnect,
}

struct ActiveSessionHandle {
    info: ActiveSessionInfo,
    cmd_tx: mpsc::UnboundedSender<SessionCommand>,
}

struct PendingPairingEntry {
    prompt: PendingPairingPrompt,
    responder: oneshot::Sender<bool>,
}

pub struct DesktopController {
    app_handle: RwLock<Option<AppHandle>>,
    identity: RwLock<DeviceIdentity>,
    trust_store: Arc<TrustedDeviceStore>,
    audio_engine: Arc<AudioEngine>,
    discovery: RwLock<Option<Arc<AutoDiscoveryService>>>,
    audio_devices_cache: RwLock<AudioDeviceSnapshot>,
    settings: RwLock<DesktopSettings>,
    control_port: RwLock<u16>,
    active_session: RwLock<Option<ActiveSessionHandle>>,
    pending_pairings: Mutex<HashMap<String, PendingPairingEntry>>,
    web_bridge: Arc<WebBridge>,
}

impl DesktopController {
    pub fn initialize() -> Result<Arc<Self>, String> {
        let identity = DeviceIdentity::load_or_create(None)
            .map_err(|e| format!("Failed to initialize device identity: {e}"))?;
        let trust_store = Arc::new(
            TrustedDeviceStore::load(identity.storage_dir())
                .map_err(|e| format!("Failed to load trusted devices: {e}"))?,
        );
        let settings = DesktopSettings::load(identity.storage_dir(), &identity.device_name);
        let audio_engine = AudioEngine::new();
        let audio_devices = audio_engine.list_devices().unwrap_or_else(|e| AudioDeviceSnapshot {
            backend: "PipeWire".into(),
            available: false,
            error_message: Some(e.to_string()),
            ..AudioDeviceSnapshot::default()
        });

        Ok(Arc::new(Self {
            app_handle: RwLock::new(None),
            identity: RwLock::new(identity),
            trust_store,
            audio_engine,
            discovery: RwLock::new(None),
            audio_devices_cache: RwLock::new(audio_devices),
            settings: RwLock::new(settings),
            control_port: RwLock::new(DEFAULT_CONTROL_PORT),
            active_session: RwLock::new(None),
            pending_pairings: Mutex::new(HashMap::new()),
            web_bridge: WebBridge::new(),
        }))
    }

    /// Starts the TCP control listener, AutoDiscoveryService, and background event relay.
    pub fn start_services(self: &Arc<Self>, app_handle: AppHandle) {
        *self.app_handle.write() = Some(app_handle);
        let ctrl = Arc::clone(self);

        tauri::async_runtime::spawn(async move {
            // 1. Bind TCP control server (prefer DEFAULT_CONTROL_PORT, fall back to ephemeral)
            let listener = match TcpListener::bind(("0.0.0.0", DEFAULT_CONTROL_PORT)).await {
                Ok(l) => l,
                Err(_) => match TcpListener::bind(("0.0.0.0", 0)).await {
                    Ok(l) => l,
                    Err(e) => {
                        ctrl.emit_error(format!("Failed to bind TCP control port: {e}"));
                        return;
                    }
                },
            };
            let actual_port = listener.local_addr().map(|a| a.port()).unwrap_or(DEFAULT_CONTROL_PORT);
            *ctrl.control_port.write() = actual_port;
            info!("WaveLink Desktop TCP control server listening on port {actual_port}");

            // 2. Start AutoDiscoveryService advertising the real bound port
            let (profile, udp_fallback) = {
                let id = ctrl.identity.read();
                let s = ctrl.settings.read();
                (
                    LocalDiscoveryProfile {
                        device_id: id.device_id.clone(),
                        device_name: s.device_name.clone(),
                        platform: Platform::current_desktop(),
                        app_version: env!("CARGO_PKG_VERSION").to_string(),
                        capabilities: vec![
                            Capability::SysCap,
                            Capability::MicCap,
                            Capability::Play,
                            Capability::VirtMic,
                            Capability::Duplex,
                        ],
                        control_port: actual_port,
                        identity_fingerprint: id.fingerprint(),
                        availability: DeviceAvailability::Available,
                    },
                    s.udp_fallback_discovery,
                )
            };
            let discovery = AutoDiscoveryService::new(profile, udp_fallback);
            if let Err(e) = discovery.start().await {
                ctrl.emit_error(format!("Discovery startup error: {e}"));
            }
            *ctrl.discovery.write() = Some(Arc::clone(&discovery));

            // Forward discovery updates to UI
            let mut disc_rx = discovery.subscribe();
            let ctrl_disc = Arc::clone(&ctrl);
            tokio::spawn(async move {
                while disc_rx.recv().await.is_ok() {
                    ctrl_disc.emit_state_snapshot();
                }
            });

            // 2.5 Start Embedded LAN QR Direct Web Receiver (Primary zero-app phone streaming!)
            let wb_hooks: Arc<dyn WebBridgeHooks> = ctrl.clone();
            match ctrl.web_bridge.start(DEFAULT_WEB_BRIDGE_PORT, wb_hooks).await {
                Ok(bound_port) => {
                    ctrl.write_instance_lock(bound_port);
                }
                Err(e) => {
                    ctrl.emit_error(format!("QR Web Receiver startup error: {e}"));
                }
            }

            ctrl.emit_state_snapshot();

            // 3. Accept incoming authenticated connections from Android devices
            loop {
                match listener.accept().await {
                    Ok((stream, remote_addr)) => {
                        let _ = stream.set_nodelay(true);
                        let ctrl_conn = Arc::clone(&ctrl);
                        tokio::spawn(async move {
                            ctrl_conn.handle_incoming_client(stream, remote_addr).await;
                        });
                    }
                    Err(e) => {
                        warn!("TCP accept error: {e}");
                        tokio::time::sleep(Duration::from_millis(200)).await;
                    }
                }
            }
        });
    }

    async fn handle_incoming_client(
        self: Arc<Self>,
        stream: tokio::net::TcpStream,
        remote_addr: SocketAddr,
    ) {
        // Reject if another active session is already streaming
        if self.active_session.read().is_some() {
            warn!("Rejecting connection from {remote_addr} because another session is active");
            return;
        }

        let caps = vec![
            Capability::SysCap,
            Capability::MicCap,
            Capability::Play,
            Capability::VirtMic,
            Capability::Duplex,
        ];

        let ctrl_pair = Arc::clone(&self);
        let pairing_cb: PairingApprovalCallback = Arc::new(move |challenge, responder| {
            let prompt = PendingPairingPrompt {
                session_id_hex: challenge.session_id_hex.clone(),
                peer_device_id: challenge.peer_device_id.clone(),
                peer_name: challenge.peer_name.clone(),
                peer_platform: challenge.peer_platform,
                pairing_code: challenge.pairing_code.clone(),
                sas_code: challenge.sas_code.clone(),
                expires_in_secs: challenge.remaining_secs(),
            };
            ctrl_pair.pending_pairings.lock().insert(
                challenge.session_id_hex,
                PendingPairingEntry { prompt, responder },
            );
            ctrl_pair.emit_state_snapshot();
        });

        // Clone identity data needed for handshake without holding RwLock across `.await`
        let identity_snapshot = {
            let guard = self.identity.read();
            DeviceIdentity::load_or_create(Some(guard.storage_dir().to_path_buf()))
        };
        let Ok(identity_for_hs) = identity_snapshot else {
            self.emit_error("Failed to access device identity for handshake".into());
            return;
        };

        let conn = match accept_control_handshake(
            stream,
            remote_addr,
            &identity_for_hs,
            caps,
            &self.trust_store,
            Some(pairing_cb),
        )
        .await
        {
            Ok(c) => c,
            Err(e) => {
                warn!("Client handshake from {remote_addr} failed: {e}");
                self.pending_pairings.lock().clear();
                self.emit_state_snapshot();
                return;
            }
        };

        self.pending_pairings.lock().clear();
        info!(
            "Authenticated WaveLink peer '{}' ({}) from {}",
            conn.peer.device_name, conn.peer.device_id, remote_addr
        );

        let default_cfg = self.settings.read().audio_config.clone();
        let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
        {
            let mut active = self.active_session.write();
            *active = Some(ActiveSessionHandle {
                info: ActiveSessionInfo {
                    peer_device_id: conn.peer.device_id.clone(),
                    peer_name: conn.peer.device_name.clone(),
                    peer_platform: conn.peer.platform,
                    mode: None,
                    streaming: false,
                    paused: false,
                    volume: 1.0,
                    gain_db: 0.0,
                    muted: false,
                    reverse_volume: 1.0,
                    reverse_muted: false,
                    audio_config: default_cfg,
                },
                cmd_tx,
            });
        }
        if let Some(disc) = self.discovery.read().as_ref() {
            disc.update_profile(None, Some(DeviceAvailability::Busy));
        }
        self.emit_state_snapshot();

        self.run_authenticated_session(conn, cmd_rx).await;

        // Clean up session state on disconnect
        self.audio_engine.stop_stream();
        *self.active_session.write() = None;
        if let Some(disc) = self.discovery.read().as_ref() {
            disc.update_profile(None, Some(DeviceAvailability::Available));
        }
        self.emit_state_snapshot();
    }

    async fn run_authenticated_session(
        self: &Arc<Self>,
        mut conn: EncryptedControlConnection,
        mut cmd_rx: mpsc::UnboundedReceiver<SessionCommand>,
    ) {
        let mut udp_transport: Option<Arc<UdpAudioTransport>> = None;
        let mut udp_recv_task: Option<tokio::task::JoinHandle<()>> = None;
        let mut client_udp_addr: Option<SocketAddr> = None;

        let mut ping_interval = tokio::time::interval(Duration::from_secs(2));
        let mut ping_seq: u64 = 1;
        let mut pending_pings: HashMap<u64, Instant> = HashMap::new();
        let session_started = Instant::now();
        let mut last_auto_br_check = Instant::now();

        loop {
            tokio::select! {
                incoming = conn.recv_encrypted() => {
                    let Ok((msg_type, bytes)) = incoming else {
                        info!("Control connection closed for peer {}", conn.peer.device_name);
                        break;
                    };
                    match msg_type {
                        MessageType::SessionStart => {
                            let Ok(req) = serde_json::from_slice::<SessionStartPayload>(&bytes) else {
                                conn.send_error(WireErrorCode::MalformedPacket, "Invalid SESSION_START").await;
                                continue;
                            };
                            if let Err(e) = req.audio_config.validate() {
                                conn.send_error(WireErrorCode::UnsupportedCodec, e.to_string()).await;
                                continue;
                            }
                            let peer_udp = SocketAddr::new(conn.peer.remote_addr.ip(), req.client_udp_port);
                            client_udp_addr = Some(peer_udp);

                            match self.start_media_bridge(
                                &conn,
                                req.mode,
                                req.audio_config.clone(),
                                peer_udp,
                                &mut udp_recv_task,
                            ).await {
                                Ok((transport, server_udp_port)) => {
                                    udp_transport = Some(transport);
                                    if let Some(h) = self.active_session.write().as_mut() {
                                        h.info.mode = Some(req.mode);
                                        h.info.streaming = true;
                                        h.info.paused = false;
                                        h.info.audio_config = req.audio_config.clone();
                                    }
                                    let _ = conn.send_encrypted(
                                        MessageType::SessionStartAck,
                                        &SessionStartAckPayload {
                                            accepted: true,
                                            mode: req.mode,
                                            server_udp_port,
                                            negotiated_config: req.audio_config,
                                            reason: None,
                                        },
                                    ).await;
                                    self.emit_state_snapshot();
                                }
                                Err(e) => {
                                    self.emit_error(e.clone());
                                    let _ = conn.send_encrypted(
                                        MessageType::SessionStartAck,
                                        &SessionStartAckPayload {
                                            accepted: false,
                                            mode: req.mode,
                                            server_udp_port: 0,
                                            negotiated_config: req.audio_config,
                                            reason: Some(e),
                                        },
                                    ).await;
                                }
                            }
                        }
                        MessageType::SessionStop => {
                            self.stop_media_bridge(&mut udp_transport, &mut udp_recv_task);
                            if let Some(h) = self.active_session.write().as_mut() {
                                h.info.streaming = false;
                                h.info.paused = false;
                            }
                            self.emit_state_snapshot();
                        }
                        MessageType::AudioConfig => {
                            let Ok(req) = serde_json::from_slice::<AudioConfigPayload>(&bytes) else {
                                continue;
                            };
                            if let Err(e) = req.config.validate() {
                                let _ = conn.send_encrypted(
                                    MessageType::AudioConfigAck,
                                    &AudioConfigAckPayload {
                                        applied: false,
                                        config: req.config,
                                        reason: Some(e.to_string()),
                                    },
                                ).await;
                                continue;
                            }
                            self.audio_engine.set_bitrate(req.config.bitrate_bps);
                            if let Some(h) = self.active_session.write().as_mut() {
                                h.info.audio_config = req.config.clone();
                            }
                            let _ = conn.send_encrypted(
                                MessageType::AudioConfigAck,
                                &AudioConfigAckPayload {
                                    applied: true,
                                    config: req.config,
                                    reason: None,
                                },
                            ).await;
                            self.emit_state_snapshot();
                        }
                        MessageType::ControlUpdate => {
                            let Ok(upd) = serde_json::from_slice::<ControlUpdatePayload>(&bytes) else {
                                continue;
                            };
                            let mut new_send_gain = None;
                            let mut new_paused = None;
                            if let Some(h) = self.active_session.write().as_mut() {
                                if let Some(v) = upd.volume {
                                    h.info.volume = v.clamp(0.0, 2.0);
                                }
                                if let Some(m) = upd.muted {
                                    h.info.muted = m;
                                }
                                if let Some(p) = upd.paused {
                                    h.info.paused = p;
                                    new_paused = Some(p);
                                }
                                new_send_gain = Some(AudioGainParams {
                                    volume: h.info.volume,
                                    gain_db: h.info.gain_db,
                                    muted: h.info.muted,
                                });
                            }
                            if let Some(g) = new_send_gain {
                                self.audio_engine.set_send_gain(g);
                            }
                            if let Some(p) = new_paused {
                                self.audio_engine.set_paused(p);
                            }
                            self.emit_state_snapshot();
                        }
                        MessageType::Ping => {
                            if let Ok(ping) = serde_json::from_slice::<PingPayload>(&bytes) {
                                let now_us = session_started.elapsed().as_micros() as u64;
                                let _ = conn.send_encrypted(
                                    MessageType::Pong,
                                    &PongPayload {
                                        ping_id: ping.ping_id,
                                        client_timestamp_us: ping.client_timestamp_us,
                                        server_timestamp_us: now_us,
                                    },
                                ).await;
                            }
                        }
                        MessageType::Pong => {
                            if let Ok(pong) = serde_json::from_slice::<PongPayload>(&bytes) {
                                if let Some(sent_at) = pending_pings.remove(&pong.ping_id) {
                                    let rtt_us = sent_at.elapsed().as_micros() as u64;
                                    self.audio_engine.metrics().record_rtt_us(rtt_us);
                                }
                            }
                        }
                        MessageType::Heartbeat => {
                            let _ = conn.send_encrypted(
                                MessageType::Heartbeat,
                                &HeartbeatPayload {
                                    uptime_ms: session_started.elapsed().as_millis() as u64,
                                    active_streaming: self.audio_engine.active_mode().is_some(),
                                },
                            ).await;
                        }
                        MessageType::Disconnect => {
                            info!("Peer '{}' disconnected gracefully", conn.peer.device_name);
                            break;
                        }
                        _ => {}
                    }
                }
                maybe_cmd = cmd_rx.recv() => {
                    let Some(cmd) = maybe_cmd else { break; };
                    match cmd {
                        SessionCommand::StartStream { mode, config } => {
                            if let Some(peer_udp) = client_udp_addr {
                                match self.start_media_bridge(&conn, mode, config.clone(), peer_udp, &mut udp_recv_task).await {
                                    Ok((transport, server_udp_port)) => {
                                        udp_transport = Some(transport);
                                        if let Some(h) = self.active_session.write().as_mut() {
                                            h.info.mode = Some(mode);
                                            h.info.streaming = true;
                                            h.info.paused = false;
                                            h.info.audio_config = config.clone();
                                        }
                                        let _ = conn.send_encrypted(
                                            MessageType::SessionStartAck,
                                            &SessionStartAckPayload {
                                                accepted: true,
                                                mode,
                                                server_udp_port,
                                                negotiated_config: config,
                                                reason: None,
                                            },
                                        ).await;
                                        self.emit_state_snapshot();
                                    }
                                    Err(e) => self.emit_error(e),
                                }
                            } else {
                                self.emit_error("Select a streaming mode on the connected Android phone first to open its audio UDP port.".into());
                            }
                        }
                        SessionCommand::StopStream => {
                            self.stop_media_bridge(&mut udp_transport, &mut udp_recv_task);
                            let _ = conn.send_encrypted(
                                MessageType::SessionStop,
                                &SessionStopPayload { reason: "Stopped from desktop".into() },
                            ).await;
                            if let Some(h) = self.active_session.write().as_mut() {
                                h.info.streaming = false;
                                h.info.paused = false;
                            }
                            self.emit_state_snapshot();
                        }
                        SessionCommand::SetPaused(paused) => {
                            self.audio_engine.set_paused(paused);
                            if let Some(h) = self.active_session.write().as_mut() {
                                h.info.paused = paused;
                            }
                            let _ = conn.send_encrypted(
                                MessageType::ControlUpdate,
                                &ControlUpdatePayload {
                                    volume: None,
                                    muted: None,
                                    paused: Some(paused),
                                    desktop_to_android_enabled: None,
                                    android_to_desktop_enabled: None,
                                },
                            ).await;
                            self.emit_state_snapshot();
                        }
                        SessionCommand::UpdateAudioConfig(cfg) => {
                            self.audio_engine.set_bitrate(cfg.bitrate_bps);
                            if let Some(h) = self.active_session.write().as_mut() {
                                h.info.audio_config = cfg.clone();
                            }
                            let _ = conn.send_encrypted(
                                MessageType::AudioConfig,
                                &AudioConfigPayload { config: cfg },
                            ).await;
                            self.emit_state_snapshot();
                        }
                        SessionCommand::UpdatePrimaryControls { volume, gain_db, muted } => {
                            self.audio_engine.set_send_gain(AudioGainParams { volume, gain_db, muted });
                            if let Some(h) = self.active_session.write().as_mut() {
                                h.info.volume = volume;
                                h.info.gain_db = gain_db;
                                h.info.muted = muted;
                            }
                            let _ = conn.send_encrypted(
                                MessageType::ControlUpdate,
                                &ControlUpdatePayload {
                                    volume: Some(volume),
                                    muted: Some(muted),
                                    paused: None,
                                    desktop_to_android_enabled: None,
                                    android_to_desktop_enabled: None,
                                },
                            ).await;
                            self.emit_state_snapshot();
                        }
                        SessionCommand::UpdateReverseControls { volume, muted } => {
                            self.audio_engine.set_recv_gain(AudioGainParams { volume, gain_db: 0.0, muted });
                            if let Some(h) = self.active_session.write().as_mut() {
                                h.info.reverse_volume = volume;
                                h.info.reverse_muted = muted;
                            }
                            self.emit_state_snapshot();
                        }
                        SessionCommand::Disconnect => {
                            let _ = conn.send_encrypted(
                                MessageType::Disconnect,
                                &DisconnectPayload { reason: "Disconnected by desktop user".into() },
                            ).await;
                            break;
                        }
                    }
                }
                _ = ping_interval.tick() => {
                    let id = ping_seq;
                    ping_seq = ping_seq.wrapping_add(1);
                    pending_pings.insert(id, Instant::now());
                    // Evict stale ping entries
                    pending_pings.retain(|_, ts| ts.elapsed() < Duration::from_secs(10));
                    let _ = conn.send_encrypted(
                        MessageType::Ping,
                        &PingPayload {
                            ping_id: id,
                            client_timestamp_us: session_started.elapsed().as_micros() as u64,
                        },
                    ).await;

                    // Automatic bitrate adaptation when enabled
                    if last_auto_br_check.elapsed() >= Duration::from_secs(5) {
                        last_auto_br_check = Instant::now();
                        let snap = self.audio_engine.metrics_snapshot();
                        if let Some(h) = self.active_session.read().as_ref() {
                            if h.info.streaming && h.info.audio_config.auto_bitrate {
                                let cur = h.info.audio_config.bitrate_bps;
                                if snap.packet_loss_percent > 3.0 && cur > 64_000 {
                                    self.audio_engine.set_bitrate((cur * 3 / 4).max(32_000));
                                } else if snap.packet_loss_percent < 0.5 && snap.jitter_ms < 15.0 {
                                    self.audio_engine.set_bitrate(cur);
                                }
                            }
                        }
                    }
                }
            }
        }

        self.stop_media_bridge(&mut udp_transport, &mut udp_recv_task);
    }

    async fn start_media_bridge(
        &self,
        conn: &EncryptedControlConnection,
        mode: StreamMode,
        config: AudioConfig,
        peer_udp_addr: SocketAddr,
        udp_recv_task: &mut Option<tokio::task::JoinHandle<()>>,
    ) -> Result<(Arc<UdpAudioTransport>, u16), String> {
        if let Some(t) = udp_recv_task.take() {
            t.abort();
        }
        let transport = Arc::new(
            UdpAudioTransport::bind(
                "0.0.0.0:0",
                &conn.session_id(),
                conn.keys.s2c_audio_key,
                conn.keys.c2s_audio_key,
            )
            .await
            .map_err(|e| format!("Failed to bind UDP audio socket: {e}"))?,
        );
        let server_udp_port = transport
            .local_port()
            .map_err(|e| format!("UDP local_port error: {e}"))?;

        let tx_transport = Arc::clone(&transport);
        let rt_handle = tokio::runtime::Handle::current();
        let first_packet = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let on_encoded: wavelink_audio::EncodedPacketCallback =
            Arc::new(move |stream_id, timestamp_us, opus_bytes| {
                let tr = Arc::clone(&tx_transport);
                let flags = if first_packet.swap(false, std::sync::atomic::Ordering::Relaxed) {
                    AUDIO_FLAG_DISCONTINUITY
                } else {
                    0
                };
                rt_handle.spawn(async move {
                    if let Err(e) = tr
                        .send_audio_to(peer_udp_addr, stream_id, flags, timestamp_us, &opus_bytes)
                        .await
                    {
                        warn!("UDP audio send error: {e}");
                    }
                });
            });

        let (cap_dev, play_dev) = {
            let s = self.settings.read();
            (
                s.selected_capture_device.clone(),
                s.selected_playback_device.clone(),
            )
        };

        self.audio_engine
            .start_stream(mode, config, cap_dev, play_dev, on_encoded)
            .map_err(|e| format!("Failed to start PipeWire audio engine: {e}"))?;

        // Spawn encrypted UDP audio receiver forwarding incoming frames to AudioEngine jitter buffer
        let rx_transport = Arc::clone(&transport);
        let engine = Arc::clone(&self.audio_engine);
        *udp_recv_task = Some(tokio::spawn(async move {
            loop {
                match rx_transport.recv_audio().await {
                    Ok((pkt, _src)) => {
                        engine.push_incoming_audio(BufferedPacket {
                            sequence: pkt.extended_sequence,
                            timestamp_us: pkt.timestamp_us,
                            opus_payload: pkt.opus_payload,
                            discontinuity: (pkt.flags & AUDIO_FLAG_DISCONTINUITY) != 0,
                        });
                    }
                    Err(e) => {
                        error!("UDP audio receive loop stopped: {e}");
                        break;
                    }
                }
            }
        }));

        Ok((transport, server_udp_port))
    }

    fn stop_media_bridge(
        &self,
        udp_transport: &mut Option<Arc<UdpAudioTransport>>,
        udp_recv_task: &mut Option<tokio::task::JoinHandle<()>>,
    ) {
        if let Some(t) = udp_recv_task.take() {
            t.abort();
        }
        *udp_transport = None;
        self.audio_engine.stop_stream();
    }

    // --- Tauri Command Handlers ---

    pub fn overview_snapshot(&self) -> AppOverviewSnapshot {
        let id = self.identity.read();
        let settings = self.settings.read().clone();
        let (mdns_active, network, discovered_devices) = match self.discovery.read().as_ref() {
            Some(d) => (d.is_mdns_active(), d.network_status(), d.discovered_devices()),
            None => (
                false,
                wavelink_network::discovery::network_monitor::inspect_network(),
                Vec::new(),
            ),
        };
        let pending_pairing = self
            .pending_pairings
            .lock()
            .values()
            .next()
            .map(|e| e.prompt.clone());

        AppOverviewSnapshot {
            device_id: id.device_id.clone(),
            device_name: settings.device_name.clone(),
            fingerprint: id.fingerprint(),
            control_port: *self.control_port.read(),
            mdns_active,
            network,
            discovered_devices,
            trusted_devices: self.trust_store.list(),
            audio_devices: self.audio_devices_cache.read().clone(),
            active_session: self.active_session.read().as_ref().map(|h| h.info.clone()),
            metrics: self.audio_engine.metrics_snapshot(),
            pending_pairing,
            web_bridge: self.web_bridge.status(),
            settings,
        }
    }

    pub fn refresh_audio_devices(&self) -> Result<AudioDeviceSnapshot, String> {
        let snap = self
            .audio_engine
            .list_devices()
            .map_err(|e| format!("PipeWire device scan failed: {e}"))?;
        *self.audio_devices_cache.write() = snap.clone();
        self.emit_state_snapshot();
        Ok(snap)
    }

    pub fn start_streaming(&self, mode: StreamMode, config: AudioConfig) -> Result<(), String> {
        config.validate().map_err(|e| e.to_string())?;
        let guard = self.active_session.read();
        let Some(handle) = guard.as_ref() else {
            return Err("No Android device is currently connected.".into());
        };
        handle
            .cmd_tx
            .send(SessionCommand::StartStream { mode, config })
            .map_err(|_| "Active session channel closed".to_string())
    }

    pub fn stop_streaming(&self) -> Result<(), String> {
        if let Some(handle) = self.active_session.read().as_ref() {
            let _ = handle.cmd_tx.send(SessionCommand::StopStream);
        } else {
            self.audio_engine.stop_stream();
        }
        Ok(())
    }

    pub fn set_stream_paused(&self, paused: bool) -> Result<(), String> {
        if let Some(handle) = self.active_session.read().as_ref() {
            let _ = handle.cmd_tx.send(SessionCommand::SetPaused(paused));
        }
        Ok(())
    }

    pub fn set_primary_audio_controls(
        &self,
        volume: f32,
        gain_db: f32,
        muted: bool,
    ) -> Result<(), String> {
        let v = volume.clamp(0.0, 2.0);
        let g = gain_db.clamp(-12.0, 12.0);
        self.audio_engine
            .set_send_gain(AudioGainParams { volume: v, gain_db: g, muted });
        if let Some(handle) = self.active_session.read().as_ref() {
            let _ = handle.cmd_tx.send(SessionCommand::UpdatePrimaryControls {
                volume: v,
                gain_db: g,
                muted,
            });
        }
        Ok(())
    }

    pub fn set_reverse_audio_controls(&self, volume: f32, muted: bool) -> Result<(), String> {
        let v = volume.clamp(0.0, 2.0);
        self.audio_engine.set_recv_gain(AudioGainParams {
            volume: v,
            gain_db: 0.0,
            muted,
        });
        if let Some(handle) = self.active_session.read().as_ref() {
            let _ = handle
                .cmd_tx
                .send(SessionCommand::UpdateReverseControls { volume: v, muted });
        }
        Ok(())
    }

    pub fn update_audio_config(&self, config: AudioConfig) -> Result<(), String> {
        config.validate().map_err(|e| e.to_string())?;
        {
            let mut s = self.settings.write();
            s.audio_config = config.clone();
            let dir = self.identity.read().storage_dir().to_path_buf();
            s.save(&dir)?;
        }
        if let Some(handle) = self.active_session.read().as_ref() {
            let _ = handle.cmd_tx.send(SessionCommand::UpdateAudioConfig(config));
        }
        self.emit_state_snapshot();
        Ok(())
    }

    pub fn set_web_bridge_enabled(&self, enabled: bool) {
        self.web_bridge.set_enabled(enabled);
    }

    pub fn set_web_bridge_source(&self, source: WebAudioSource) -> Result<(), String> {
        self.web_bridge.set_source(source)
    }

    pub fn set_web_bridge_mute_laptop(&self, mute_laptop: bool) -> Result<(), String> {
        self.web_bridge.set_mute_desktop_speakers(mute_laptop)
    }

    pub fn set_web_bridge_require_approval(&self, require: bool) {
        self.web_bridge.set_require_approval(require);
    }

    pub fn set_web_bridge_max_listeners(&self, max: usize) {
        self.web_bridge.set_max_listeners(max);
    }

    pub fn approve_web_listener(&self, listener_id: u64, approve: bool) {
        self.web_bridge.approve_listener(listener_id, approve);
    }

    pub fn set_web_bridge_ip(&self, ip: Option<String>) {
        self.web_bridge.set_selected_ip(ip);
    }

    pub fn rotate_web_bridge_qr(&self) {
        self.web_bridge.rotate_credentials();
    }

    pub fn kick_web_listener(&self, listener_id: u64) {
        self.web_bridge.kick_listener(listener_id);
    }

    pub fn set_web_bridge_paused(&self, paused: bool) {
        self.web_bridge.set_paused(paused);
        self.audio_engine.set_paused(paused);
    }

    pub fn set_web_bridge_audio_controls(&self, volume: f32, muted: bool) {
        let v = volume.clamp(0.0, 2.0);
        self.web_bridge.set_audio_controls(v, muted);
        self.audio_engine.set_send_gain(AudioGainParams {
            volume: v,
            gain_db: 0.0,
            muted,
        });
    }

    pub fn disconnect_session(&self) -> Result<(), String> {
        if let Some(handle) = self.active_session.read().as_ref() {
            let _ = handle.cmd_tx.send(SessionCommand::Disconnect);
        }
        self.web_bridge.disconnect_all_listeners(1000);
        self.audio_engine.stop_pcm_broadcast();
        Ok(())
    }

    pub fn respond_to_pairing(&self, session_id_hex: &str, approve: bool) -> Result<(), String> {
        let entry = self.pending_pairings.lock().remove(session_id_hex);
        if let Some(e) = entry {
            let _ = e.responder.send(approve);
            self.emit_state_snapshot();
            Ok(())
        } else {
            Err("Pairing prompt has already expired or been handled.".into())
        }
    }

    pub fn rename_trusted_device(&self, device_id: &str, alias: String) -> Result<(), String> {
        self.trust_store
            .rename(device_id, Some(alias))
            .map_err(|e| e.to_string())?;
        self.emit_state_snapshot();
        Ok(())
    }

    pub fn set_trusted_auto_connect(&self, device_id: &str, enabled: bool) -> Result<(), String> {
        self.trust_store
            .set_auto_connect(device_id, enabled)
            .map_err(|e| e.to_string())?;
        self.emit_state_snapshot();
        Ok(())
    }

    pub fn revoke_trusted_device(&self, device_id: &str) -> Result<(), String> {
        self.trust_store
            .revoke(device_id)
            .map_err(|e| e.to_string())?;
        // Immediately disconnect if currently connected to the revoked device
        let disconnect_needed = self
            .active_session
            .read()
            .as_ref()
            .map(|h| h.info.peer_device_id == device_id)
            .unwrap_or(false);
        if disconnect_needed {
            let _ = self.disconnect_session();
        }
        self.emit_state_snapshot();
        Ok(())
    }

    pub fn remove_trusted_device(&self, device_id: &str) -> Result<(), String> {
        self.trust_store
            .remove(device_id)
            .map_err(|e| e.to_string())?;
        self.emit_state_snapshot();
        Ok(())
    }

    pub fn update_settings(&self, new_settings: DesktopSettings) -> Result<(), String> {
        new_settings.audio_config.validate().map_err(|e| e.to_string())?;
        let dir = {
            let mut id = self.identity.write();
            if new_settings.device_name != id.device_name {
                id.set_device_name(new_settings.device_name.clone())
                    .map_err(|e| e.to_string())?;
            }
            id.storage_dir().to_path_buf()
        };
        new_settings.save(&dir)?;
        if let Some(disc) = self.discovery.read().as_ref() {
            disc.set_udp_fallback_enabled(new_settings.udp_fallback_discovery);
            disc.update_profile(Some(new_settings.device_name.clone()), None);
        }
        *self.settings.write() = new_settings;
        self.emit_state_snapshot();
        Ok(())
    }

    pub fn minimize_to_tray_enabled(&self) -> bool {
        self.settings.read().minimize_to_tray
    }

    pub fn check_or_register_single_instance(&self) -> bool {
        let lock_path = self.identity.read().storage_dir().join(".instance");
        if let Ok(raw) = std::fs::read_to_string(&lock_path) {
            if let Some((port_str, secret)) = raw.trim().split_once(':') {
                if let Ok(port) = port_str.parse::<u16>() {
                    if crate::web_bridge::try_focus_existing_instance(port, secret) {
                        info!("WaveLink Desktop is already running on port {port}; focused existing window.");
                        return true;
                    }
                }
            }
        }
        let secret = crate::web_bridge::generate_local_secret();
        self.web_bridge.set_local_focus_secret(secret);
        false
    }

    fn write_instance_lock(&self, port: u16) {
        let dir = self.identity.read().storage_dir().to_path_buf();
        let lock_path = dir.join(".instance");
        let secret = crate::web_bridge::generate_local_secret();
        self.web_bridge.set_local_focus_secret(secret.clone());
        let _ = std::fs::create_dir_all(&dir);
        let content = format!("{port}:{secret}\n");
        if std::fs::write(&lock_path, content).is_ok() {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&lock_path, std::fs::Permissions::from_mode(0o600));
            }
        }
    }

    pub fn shutdown(&self) {
        let lock_path = self.identity.read().storage_dir().join(".instance");
        let _ = std::fs::remove_file(lock_path);
        let _ = self.disconnect_session();
        self.web_bridge.shutdown();
        self.audio_engine.stop_pcm_broadcast();
        self.audio_engine.stop_stream();
        if let Some(disc) = self.discovery.read().as_ref() {
            disc.stop();
        }
    }

    fn emit_state_snapshot(&self) {
        if let Some(app) = self.app_handle.read().as_ref() {
            let _ = app.emit("wavelink://state-updated", self.overview_snapshot());
        }
    }

    fn emit_error(&self, message: String) {
        warn!("WaveLink Desktop error: {message}");
        if let Some(app) = self.app_handle.read().as_ref() {
            let _ = app.emit("wavelink://error", message);
        }
    }
}

impl WebBridgeHooks for DesktopController {
    fn device_name(&self) -> String {
        self.settings.read().device_name.clone()
    }

    fn available_lan_ips(&self) -> Vec<String> {
        let net = match self.discovery.read().as_ref() {
            Some(d) => d.network_status(),
            None => wavelink_network::discovery::network_monitor::inspect_network(),
        };
        let mut ips: Vec<String> = Vec::new();
        // Prioritize Wi-Fi and Ethernet LAN interfaces before VPN/other
        for iface in &net.interfaces {
            let is_lan = matches!(
                iface.kind,
                wavelink_network::discovery::network_monitor::ConnectionKind::Wifi
                    | wavelink_network::discovery::network_monitor::ConnectionKind::Ethernet
            );
            let ip_str = iface.ipv4.to_string();
            if is_lan && !ips.contains(&ip_str) {
                ips.push(ip_str);
            }
        }
        for iface in &net.interfaces {
            let ip_str = iface.ipv4.to_string();
            if !ips.contains(&ip_str) {
                ips.push(ip_str);
            }
        }
        if ips.is_empty() {
            if let Some(ip) = net.diagnostic_ipv4 {
                ips.push(ip);
            }
        }
        ips
    }

    fn start_web_capture(
        &self,
        source: WebAudioSource,
        mute_desktop_speakers: bool,
    ) -> Result<(), String> {
        let (cfg, cap_dev) = {
            let s = self.settings.read();
            (s.audio_config.clone(), s.selected_capture_device.clone())
        };
        let wb = Arc::clone(&self.web_bridge);
        let on_pcm: wavelink_audio::PcmFrameCallback =
            Arc::new(move |sr, ch, pcm| wb.push_pcm_frame(sr, ch, pcm));

        self.audio_engine
            .start_pcm_broadcast(
                source.to_capture_kind(),
                cfg,
                cap_dev,
                mute_desktop_speakers,
                on_pcm,
            )
            .map_err(|e| {
                let msg = format!("Failed to start audio capture for QR phone streaming: {e}");
                self.emit_error(msg.clone());
                msg
            })
    }

    fn stop_web_capture(&self) {
        self.audio_engine.stop_pcm_broadcast();
    }

    fn is_web_capturing(&self) -> bool {
        self.audio_engine.is_pcm_broadcasting()
    }

    fn on_web_bridge_changed(&self) {
        self.emit_state_snapshot();
    }

    fn focus_main_window(&self) {
        if let Some(app) = self.app_handle.read().as_ref() {
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.unminimize();
                let _ = w.show();
                let _ = w.set_focus();
            }
        }
    }
}
