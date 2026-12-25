//! `AutoDiscoveryService`: Zero-configuration local-network device discovery.
//!
//! Combines:
//! 1. Primary DNS-SD / mDNS (`_wavelink._tcp.local.`) via `mdns-sd`.
//! 2. Controlled UDP LAN fallback discovery (`239.255.48.20:48201` + subnet broadcast `48201`)
//!    with nonce verification, strict framing validation, and rate limiting.
//! 3. Continuous interface change monitoring for automatic recovery after Wi-Fi reconnects.
//! 4. Deduplication by `device_id`, stale peer expiration, and reactive event broadcasting.

pub mod network_monitor;

use crate::error::{NetworkError, Result};
use mdns_sd::{ServiceDaemon, ServiceEvent, ServiceInfo};
use network_monitor::{
    inspect_network, lan_broadcast_targets, network_state_signature, NetworkStatusSnapshot,
};
use parking_lot::RwLock;
use rand::rngs::OsRng;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use socket2::{Domain, Protocol, Socket, Type};
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket as StdUdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::net::UdpSocket;
use tokio::sync::broadcast;
use tokio::task::JoinHandle;
use tracing::{debug, info, warn};
use wavelink_protocol::{
    Capability, DeviceAvailability, DiscoverPayload, DiscoverResponsePayload, DiscoveryFrame,
    MessageType, Platform, DISCOVERY_MULTICAST_V4, DISCOVERY_UDP_PORT, MAX_DISCOVERY_PAYLOAD_LEN,
    MDNS_SERVICE_TYPE, PROTOCOL_IDENTIFIER, PROTOCOL_VERSION,
};

/// How long a discovered device stays listed without being refreshed before removal.
pub const DEVICE_STALE_TTL: Duration = Duration::from_secs(20);
const PROBE_NONCE_TTL: Duration = Duration::from_secs(10);
const UDP_RATE_LIMIT_MAX_PER_SEC: usize = 10;

/// Local advertisement configuration exposed over mDNS and UDP discovery.
#[derive(Debug, Clone)]
pub struct LocalDiscoveryProfile {
    pub device_id: String,
    pub device_name: String,
    pub platform: Platform,
    pub app_version: String,
    pub capabilities: Vec<Capability>,
    pub control_port: u16,
    pub identity_fingerprint: String,
    pub availability: DeviceAvailability,
}

/// Discovered remote WaveLink peer.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DiscoveredDevice {
    pub device_id: String,
    pub device_name: String,
    pub platform: Platform,
    pub app_version: String,
    pub protocol_version: u8,
    pub capabilities: Vec<Capability>,
    pub address: IpAddr,
    pub control_port: u16,
    pub identity_fingerprint: String,
    pub availability: DeviceAvailability,
    pub discovered_via: DiscoverySource,
    pub last_seen_unix: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiscoverySource {
    Mdns,
    UdpFallback,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum DiscoveryEvent {
    DeviceUpserted { device: DiscoveredDevice },
    DeviceRemoved { device_id: String },
    NetworkChanged { status: NetworkStatusSnapshot },
}

#[derive(Debug, Clone)]
struct PeerEntry {
    device: DiscoveredDevice,
    last_seen: Instant,
    mdns_fullname: Option<String>,
}

/// Deterministic pure registry managing deduplication, validation, stale expiry, and nonce checking.
/// Exposed directly for thorough unit and integration testing without needing physical LAN interfaces.
pub struct DiscoveryRegistry {
    local_device_id: String,
    peers: HashMap<String, PeerEntry>,
    active_nonces: HashMap<String, Instant>,
    peer_rate_limits: HashMap<IpAddr, Vec<Instant>>,
}

impl DiscoveryRegistry {
    pub fn new(local_device_id: String) -> Self {
        Self {
            local_device_id,
            peers: HashMap::new(),
            active_nonces: HashMap::new(),
            peer_rate_limits: HashMap::new(),
        }
    }

    pub fn register_probe_nonce(&mut self, nonce: String, now: Instant) {
        self.prune_nonces(now);
        self.active_nonces.insert(nonce, now);
    }

    pub fn validate_probe_nonce(&mut self, nonce: &str, now: Instant) -> bool {
        self.prune_nonces(now);
        self.active_nonces.contains_key(nonce)
    }

    fn prune_nonces(&mut self, now: Instant) {
        self.active_nonces
            .retain(|_, ts| now.saturating_duration_since(*ts) <= PROBE_NONCE_TTL);
    }

    pub fn check_udp_rate_limit(&mut self, addr: IpAddr, now: Instant) -> bool {
        let entries = self.peer_rate_limits.entry(addr).or_default();
        entries.retain(|ts| now.saturating_duration_since(*ts) < Duration::from_secs(1));
        if entries.len() >= UDP_RATE_LIMIT_MAX_PER_SEC {
            return false;
        }
        entries.push(now);
        true
    }

    /// Inserts or updates a peer, deduplicating strictly by `device_id` and ignoring self.
    pub fn upsert(
        &mut self,
        device: DiscoveredDevice,
        mdns_fullname: Option<String>,
        now: Instant,
    ) -> Option<DiscoveredDevice> {
        if device.device_id == self.local_device_id {
            return None;
        }
        if device.protocol_version != PROTOCOL_VERSION {
            return None;
        }

        // Preserve mDNS fullname if an update arrives via UDP fallback for the same device_id.
        let merged_fullname = mdns_fullname.or_else(|| {
            self.peers
                .get(&device.device_id)
                .and_then(|e| e.mdns_fullname.clone())
        });

        self.peers.insert(
            device.device_id.clone(),
            PeerEntry {
                device: device.clone(),
                last_seen: now,
                mdns_fullname: merged_fullname,
            },
        );
        Some(device)
    }

    pub fn remove_by_device_id(&mut self, device_id: &str) -> bool {
        self.peers.remove(device_id).is_some()
    }

    pub fn remove_by_mdns_fullname(&mut self, fullname: &str) -> Option<String> {
        let target_id = self
            .peers
            .iter()
            .find(|(_, entry)| entry.mdns_fullname.as_deref() == Some(fullname))
            .map(|(id, _)| id.clone());
        if let Some(ref id) = target_id {
            self.peers.remove(id);
        }
        target_id
    }

    /// Removes devices not refreshed within `ttl`, returning removed `device_id`s.
    pub fn prune_stale(&mut self, ttl: Duration, now: Instant) -> Vec<String> {
        let mut removed = Vec::new();
        self.peers.retain(|id, entry| {
            let alive = now.saturating_duration_since(entry.last_seen) <= ttl;
            if !alive {
                removed.push(id.clone());
            }
            alive
        });
        removed
    }

    pub fn list(&self) -> Vec<DiscoveredDevice> {
        let mut out: Vec<_> = self.peers.values().map(|e| e.device.clone()).collect();
        out.sort_by(|a, b| a.device_name.cmp(&b.device_name));
        out
    }

    pub fn get(&self, device_id: &str) -> Option<DiscoveredDevice> {
        self.peers.get(device_id).map(|e| e.device.clone())
    }
}

/// Active automatic discovery service running mDNS + controlled UDP fallback + network monitoring.
pub struct AutoDiscoveryService {
    profile: Arc<RwLock<LocalDiscoveryProfile>>,
    registry: Arc<RwLock<DiscoveryRegistry>>,
    network_status: Arc<RwLock<NetworkStatusSnapshot>>,
    events_tx: broadcast::Sender<DiscoveryEvent>,
    mdns_active: Arc<AtomicBool>,
    udp_fallback_enabled: Arc<AtomicBool>,
    shutdown: Arc<AtomicBool>,
    mdns_daemon: Arc<RwLock<Option<ServiceDaemon>>>,
    registered_mdns_fullname: Arc<RwLock<Option<String>>>,
    tasks: RwLock<Vec<JoinHandle<()>>>,
}

impl AutoDiscoveryService {
    pub fn new(profile: LocalDiscoveryProfile, udp_fallback_enabled: bool) -> Arc<Self> {
        let (events_tx, _) = broadcast::channel(128);
        let registry = DiscoveryRegistry::new(profile.device_id.clone());
        let initial_net = inspect_network();
        Arc::new(Self {
            profile: Arc::new(RwLock::new(profile)),
            registry: Arc::new(RwLock::new(registry)),
            network_status: Arc::new(RwLock::new(initial_net)),
            events_tx,
            mdns_active: Arc::new(AtomicBool::new(false)),
            udp_fallback_enabled: Arc::new(AtomicBool::new(udp_fallback_enabled)),
            shutdown: Arc::new(AtomicBool::new(false)),
            mdns_daemon: Arc::new(RwLock::new(None)),
            registered_mdns_fullname: Arc::new(RwLock::new(None)),
            tasks: RwLock::new(Vec::new()),
        })
    }

    pub fn subscribe(&self) -> broadcast::Receiver<DiscoveryEvent> {
        self.events_tx.subscribe()
    }

    pub fn discovered_devices(&self) -> Vec<DiscoveredDevice> {
        self.registry.read().list()
    }

    pub fn get_device(&self, device_id: &str) -> Option<DiscoveredDevice> {
        self.registry.read().get(device_id)
    }

    pub fn network_status(&self) -> NetworkStatusSnapshot {
        self.network_status.read().clone()
    }

    pub fn is_mdns_active(&self) -> bool {
        self.mdns_active.load(Ordering::Relaxed)
    }

    pub fn set_udp_fallback_enabled(&self, enabled: bool) {
        self.udp_fallback_enabled.store(enabled, Ordering::Relaxed);
    }

    /// Updates advertised availability (`Available`, `Busy`, etc.) or renamed device name.
    pub fn update_profile(&self, device_name: Option<String>, availability: Option<DeviceAvailability>) {
        {
            let mut p = self.profile.write();
            if let Some(name) = device_name {
                p.device_name = name;
            }
            if let Some(avail) = availability {
                p.availability = avail;
            }
        }
        let _ = self.reregister_mdns();
    }

    /// Starts mDNS advertisement & browsing, UDP fallback listener/prober, stale cleaner, and network monitor.
    pub async fn start(self: &Arc<Self>) -> Result<()> {
        self.shutdown.store(false, Ordering::SeqCst);

        // 1. Start mDNS daemon (advertise + browse)
        if let Err(e) = self.start_mdns() {
            warn!("mDNS unavailable ({e}); relying on controlled UDP fallback discovery");
            self.mdns_active.store(false, Ordering::Relaxed);
        }

        // 2. Start controlled UDP fallback responder & periodic prober
        self.start_udp_fallback_tasks().await;

        // 3. Start stale device pruning + network change recovery loop
        self.start_maintenance_loop();

        Ok(())
    }

    /// Stops discovery cleanly and unregisters mDNS announcements.
    pub fn stop(&self) {
        self.shutdown.store(true, Ordering::SeqCst);
        for task in self.tasks.write().drain(..) {
            task.abort();
        }
        if let Some(daemon) = self.mdns_daemon.write().take() {
            if let Some(fullname) = self.registered_mdns_fullname.write().take() {
                let _ = daemon.unregister(&fullname);
            }
            let _ = daemon.shutdown();
        }
        self.mdns_active.store(false, Ordering::Relaxed);
    }

    fn start_mdns(self: &Arc<Self>) -> Result<()> {
        let daemon = ServiceDaemon::new()
            .map_err(|e| NetworkError::Discovery(format!("failed to create mDNS daemon: {e}")))?;

        let service_info = build_mdns_service_info(&self.profile.read())?;
        let fullname = service_info.get_fullname().to_string();
        daemon
            .register(service_info)
            .map_err(|e| NetworkError::Discovery(format!("failed to register mDNS service: {e}")))?;

        let receiver = daemon
            .browse(MDNS_SERVICE_TYPE)
            .map_err(|e| NetworkError::Discovery(format!("failed to browse mDNS service: {e}")))?;

        *self.mdns_daemon.write() = Some(daemon);
        *self.registered_mdns_fullname.write() = Some(fullname);
        self.mdns_active.store(true, Ordering::Relaxed);

        let svc = Arc::clone(self);
        let handle = tokio::task::spawn_blocking(move || {
            while !svc.shutdown.load(Ordering::Relaxed) {
                match receiver.recv_timeout(Duration::from_millis(500)) {
                    Ok(event) => svc.handle_mdns_event(event),
                    Err(e) => {
                        if e.to_string().contains("timed out") {
                            continue;
                        }
                        break;
                    }
                }
            }
        });
        self.tasks.write().push(handle);
        info!("mDNS AutoDiscoveryService active on {MDNS_SERVICE_TYPE}");
        Ok(())
    }

    fn reregister_mdns(&self) -> Result<()> {
        let daemon_guard = self.mdns_daemon.read();
        let Some(daemon) = daemon_guard.as_ref() else {
            return Ok(());
        };
        if let Some(old_fullname) = self.registered_mdns_fullname.write().take() {
            let _ = daemon.unregister(&old_fullname);
        }
        let info = build_mdns_service_info(&self.profile.read())?;
        let fullname = info.get_fullname().to_string();
        daemon
            .register(info)
            .map_err(|e| NetworkError::Discovery(format!("mDNS re-register failed: {e}")))?;
        *self.registered_mdns_fullname.write() = Some(fullname);
        Ok(())
    }

    fn handle_mdns_event(&self, event: ServiceEvent) {
        match event {
            ServiceEvent::ServiceResolved(info) => {
                if let Some(device) = parse_mdns_service_info(&info) {
                    let fullname = info.get_fullname().to_string();
                    let inserted = self
                        .registry
                        .write()
                        .upsert(device, Some(fullname), Instant::now());
                    if let Some(dev) = inserted {
                        let _ = self
                            .events_tx
                            .send(DiscoveryEvent::DeviceUpserted { device: dev });
                    }
                }
            }
            ServiceEvent::ServiceRemoved(_, fullname) => {
                if let Some(removed_id) = self.registry.write().remove_by_mdns_fullname(&fullname) {
                    let _ = self.events_tx.send(DiscoveryEvent::DeviceRemoved {
                        device_id: removed_id,
                    });
                }
            }
            _ => {}
        }
    }

    async fn start_udp_fallback_tasks(self: &Arc<Self>) {
        let Ok(std_sock) = create_reusable_udp_discovery_socket(DISCOVERY_UDP_PORT) else {
            warn!("Could not bind UDP fallback discovery socket on port {DISCOVERY_UDP_PORT}");
            return;
        };
        let Ok(socket) = UdpSocket::from_std(std_sock) else {
            warn!("Failed to convert UDP fallback socket into Tokio socket");
            return;
        };
        let socket = Arc::new(socket);

        // Listener task: responds to valid DISCOVER probes and ingests valid DISCOVER_RESPONSE frames
        let recv_sock = Arc::clone(&socket);
        let svc_recv = Arc::clone(self);
        let recv_handle = tokio::spawn(async move {
            let mut buf = vec![0u8; MAX_DISCOVERY_PAYLOAD_LEN + 64];
            let mut resp_seq: u32 = 1;
            while !svc_recv.shutdown.load(Ordering::Relaxed) {
                let Ok((len, src_addr)) = recv_sock.recv_from(&mut buf).await else {
                    continue;
                };
                if !svc_recv.udp_fallback_enabled.load(Ordering::Relaxed) {
                    continue;
                }
                if !svc_recv
                    .registry
                    .write()
                    .check_udp_rate_limit(src_addr.ip(), Instant::now())
                {
                    debug!("Rate-limited discovery UDP packet from {}", src_addr.ip());
                    continue;
                }
                let Ok(frame) = DiscoveryFrame::decode(&buf[..len]) else {
                    continue;
                };
                match frame.header.msg_type {
                    MessageType::Discover => {
                        let Ok(req) = serde_json::from_slice::<DiscoverPayload>(&frame.payload) else {
                            continue;
                        };
                        let profile = svc_recv.profile.read().clone();
                        if req.protocol != PROTOCOL_IDENTIFIER
                            || req.protocol_version != PROTOCOL_VERSION
                            || req.device_id == profile.device_id
                            || req.nonce.len() < 16
                        {
                            continue;
                        }
                        let resp = DiscoverResponsePayload {
                            protocol: PROTOCOL_IDENTIFIER.to_string(),
                            protocol_version: PROTOCOL_VERSION,
                            device_id: profile.device_id,
                            device_name: profile.device_name,
                            platform: profile.platform,
                            app_version: profile.app_version,
                            capabilities: profile.capabilities,
                            control_port: profile.control_port,
                            identity_fingerprint: profile.identity_fingerprint,
                            status: profile.availability.as_txt_str().to_string(),
                            nonce: req.nonce,
                        };
                        if let Ok(payload) = serde_json::to_vec(&resp) {
                            if let Ok(reply_frame) = DiscoveryFrame::new(
                                MessageType::DiscoverResponse,
                                resp_seq,
                                payload,
                            ) {
                                resp_seq = resp_seq.wrapping_add(1);
                                let _ = recv_sock.send_to(&reply_frame.encode(), src_addr).await;
                            }
                        }
                    }
                    MessageType::DiscoverResponse => {
                        let Ok(resp) =
                            serde_json::from_slice::<DiscoverResponsePayload>(&frame.payload)
                        else {
                            continue;
                        };
                        if resp.protocol != PROTOCOL_IDENTIFIER
                            || resp.protocol_version != PROTOCOL_VERSION
                        {
                            continue;
                        }
                        let valid_nonce = svc_recv
                            .registry
                            .write()
                            .validate_probe_nonce(&resp.nonce, Instant::now());
                        if !valid_nonce {
                            debug!("Ignoring unsolicited UDP discovery response from {}", src_addr.ip());
                            continue;
                        }
                        let device = DiscoveredDevice {
                            device_id: resp.device_id,
                            device_name: resp.device_name,
                            platform: resp.platform,
                            app_version: resp.app_version,
                            protocol_version: resp.protocol_version,
                            capabilities: resp.capabilities,
                            address: src_addr.ip(),
                            control_port: resp.control_port,
                            identity_fingerprint: resp.identity_fingerprint,
                            availability: DeviceAvailability::from_txt_str(&resp.status),
                            discovered_via: DiscoverySource::UdpFallback,
                            last_seen_unix: unix_now(),
                        };
                        if let Some(upserted) =
                            svc_recv.registry.write().upsert(device, None, Instant::now())
                        {
                            let _ = svc_recv
                                .events_tx
                                .send(DiscoveryEvent::DeviceUpserted { device: upserted });
                        }
                    }
                    _ => {}
                }
            }
        });

        // Controlled periodic probe task (every 4s, never aggressive scanning)
        let probe_sock = Arc::clone(&socket);
        let svc_probe = Arc::clone(self);
        let probe_handle = tokio::spawn(async move {
            let mut seq: u32 = 1;
            let multicast_dest = SocketAddr::from((Ipv4Addr::from(DISCOVERY_MULTICAST_V4), DISCOVERY_UDP_PORT));
            let mut interval = tokio::time::interval(Duration::from_secs(4));
            while !svc_probe.shutdown.load(Ordering::Relaxed) {
                interval.tick().await;
                if !svc_probe.udp_fallback_enabled.load(Ordering::Relaxed) {
                    continue;
                }
                let net_snap = svc_probe.network_status.read().clone();
                if !net_snap.connected {
                    continue;
                }

                let mut nonce_bytes = [0u8; 16];
                OsRng.fill_bytes(&mut nonce_bytes);
                let nonce = hex::encode(nonce_bytes);
                svc_probe
                    .registry
                    .write()
                    .register_probe_nonce(nonce.clone(), Instant::now());

                let profile = svc_probe.profile.read().clone();
                let probe = DiscoverPayload {
                    protocol: PROTOCOL_IDENTIFIER.to_string(),
                    protocol_version: PROTOCOL_VERSION,
                    device_id: profile.device_id,
                    service_port: profile.control_port,
                    nonce,
                };
                let Ok(payload) = serde_json::to_vec(&probe) else {
                    continue;
                };
                let Ok(frame) = DiscoveryFrame::new(MessageType::Discover, seq, payload) else {
                    continue;
                };
                seq = seq.wrapping_add(1);
                let encoded = frame.encode();

                // Multicast (TTL=1)
                let _ = probe_sock.send_to(&encoded, multicast_dest).await;
                // Controlled subnet broadcasts on active non-VPN LAN interfaces
                for bcast_ip in lan_broadcast_targets(&net_snap) {
                    let _ = probe_sock
                        .send_to(&encoded, SocketAddr::from((bcast_ip, DISCOVERY_UDP_PORT)))
                        .await;
                }
            }
        });

        let mut tasks = self.tasks.write();
        tasks.push(recv_handle);
        tasks.push(probe_handle);
    }

    fn start_maintenance_loop(self: &Arc<Self>) {
        let svc = Arc::clone(self);
        let handle = tokio::spawn(async move {
            let mut last_sig = network_state_signature(&svc.network_status.read());
            let mut ticker = tokio::time::interval(Duration::from_secs(3));
            while !svc.shutdown.load(Ordering::Relaxed) {
                ticker.tick().await;

                // 1. Prune stale devices
                let removed = svc
                    .registry
                    .write()
                    .prune_stale(DEVICE_STALE_TTL, Instant::now());
                for device_id in removed {
                    let _ = svc
                        .events_tx
                        .send(DiscoveryEvent::DeviceRemoved { device_id });
                }

                // 2. Detect network interface / Wi-Fi changes and recover discovery automatically
                let current_net = inspect_network();
                let current_sig = network_state_signature(&current_net);
                if current_sig != last_sig {
                    info!("Network interface state changed; refreshing WaveLink discovery");
                    last_sig = current_sig;
                    *svc.network_status.write() = current_net.clone();
                    let _ = svc.events_tx.send(DiscoveryEvent::NetworkChanged {
                        status: current_net.clone(),
                    });
                    if current_net.connected {
                        if let Err(e) = svc.reregister_mdns() {
                            warn!("mDNS re-registration after network change failed: {e}");
                        }
                    }
                }
            }
        });
        self.tasks.write().push(handle);
    }
}

fn build_mdns_service_info(profile: &LocalDiscoveryProfile) -> Result<ServiceInfo> {
    let short_id: String = profile
        .device_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(8)
        .collect();
    let sanitized_name: String = profile
        .device_name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .take(32)
        .collect();
    let instance_name = format!("wavelink-{sanitized_name}-{short_id}");
    let host_label = format!("{instance_name}.local.");

    let caps_str = profile
        .capabilities
        .iter()
        .map(|c| c.as_txt_token())
        .collect::<Vec<_>>()
        .join(",");

    let mut props = HashMap::new();
    props.insert("id".to_string(), profile.device_id.clone());
    props.insert("name".to_string(), profile.device_name.clone());
    props.insert(
        "platform".to_string(),
        profile.platform.as_txt_str().to_string(),
    );
    props.insert("ver".to_string(), profile.app_version.clone());
    props.insert("proto".to_string(), PROTOCOL_VERSION.to_string());
    props.insert("caps".to_string(), caps_str);
    props.insert("fp".to_string(), profile.identity_fingerprint.clone());
    props.insert(
        "status".to_string(),
        profile.availability.as_txt_str().to_string(),
    );

    let info = ServiceInfo::new(
        MDNS_SERVICE_TYPE,
        &instance_name,
        &host_label,
        "",
        profile.control_port,
        Some(props),
    )
    .map_err(|e| NetworkError::Discovery(format!("invalid mDNS ServiceInfo: {e}")))?
    .enable_addr_auto();

    Ok(info)
}

fn parse_mdns_service_info(info: &ServiceInfo) -> Option<DiscoveredDevice> {
    let props = info.get_properties();
    let device_id = props.get_property_val_str("id")?.to_string();
    let device_name = props.get_property_val_str("name")?.to_string();
    let platform = Platform::from_txt_str(props.get_property_val_str("platform")?)?;
    let app_version = props.get_property_val_str("ver").unwrap_or("0.1.0").to_string();
    let proto: u8 = props.get_property_val_str("proto")?.parse().ok()?;
    let fp = props.get_property_val_str("fp").unwrap_or("").to_string();
    let status = DeviceAvailability::from_txt_str(
        props.get_property_val_str("status").unwrap_or("avail"),
    );

    let capabilities = props
        .get_property_val_str("caps")
        .unwrap_or("")
        .split(',')
        .filter_map(Capability::from_txt_token)
        .collect();

    // Prefer non-loopback IPv4 address for reliable LAN UDP media transport
    let address = info
        .get_addresses_v4()
        .into_iter()
        .map(|a| IpAddr::V4(*a))
        .find(|ip| network_monitor::is_valid_lan_ip(*ip))
        .or_else(|| {
            info.get_addresses()
                .iter()
                .copied()
                .find(|ip| network_monitor::is_valid_lan_ip(*ip))
        })?;

    Some(DiscoveredDevice {
        device_id,
        device_name,
        platform,
        app_version,
        protocol_version: proto,
        capabilities,
        address,
        control_port: info.get_port(),
        identity_fingerprint: fp,
        availability: status,
        discovered_via: DiscoverySource::Mdns,
        last_seen_unix: unix_now(),
    })
}

fn create_reusable_udp_discovery_socket(port: u16) -> std::io::Result<StdUdpSocket> {
    let socket = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    socket.set_reuse_address(true)?;
    #[cfg(unix)]
    let _ = socket.set_reuse_port(true);
    socket.set_broadcast(true)?;
    socket.set_multicast_ttl_v4(1)?;
    socket.set_nonblocking(true)?;
    let addr = SocketAddr::from((Ipv4Addr::UNSPECIFIED, port));
    socket.bind(&addr.into())?;
    let _ = socket.join_multicast_v4(&Ipv4Addr::from(DISCOVERY_MULTICAST_V4), &Ipv4Addr::UNSPECIFIED);
    Ok(socket.into())
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_device(id: &str, name: &str, ip: [u8; 4]) -> DiscoveredDevice {
        DiscoveredDevice {
            device_id: id.into(),
            device_name: name.into(),
            platform: Platform::Linux,
            app_version: "0.1.0".into(),
            protocol_version: PROTOCOL_VERSION,
            capabilities: vec![Capability::SysCap, Capability::Play],
            address: IpAddr::V4(Ipv4Addr::from(ip)),
            control_port: 48200,
            identity_fingerprint: "0123456789abcdef".into(),
            availability: DeviceAvailability::Available,
            discovered_via: DiscoverySource::Mdns,
            last_seen_unix: 1,
        }
    }

    #[test]
    fn discovery_deduplicates_ignores_self_and_expires_stale() {
        let mut reg = DiscoveryRegistry::new("local-self".into());
        let t0 = Instant::now();

        // Self ignored
        assert!(reg
            .upsert(sample_device("local-self", "Me", [192, 168, 1, 10]), None, t0)
            .is_none());

        // Multiple computers discovered
        assert!(reg
            .upsert(
                sample_device("desk-1", "Fedora Studio", [192, 168, 1, 13]),
                Some("desk-1._wavelink._tcp.local.".into()),
                t0
            )
            .is_some());
        assert!(reg
            .upsert(
                sample_device("desk-2", "Fedora Laptop", [192, 168, 1, 14]),
                None,
                t0
            )
            .is_some());

        // Duplicate advertisement updates without creating duplicate entries
        let mut updated = sample_device("desk-1", "Fedora Studio Renamed", [192, 168, 1, 13]);
        updated.discovered_via = DiscoverySource::UdpFallback;
        reg.upsert(updated, None, t0 + Duration::from_secs(5));
        assert_eq!(reg.list().len(), 2);
        assert_eq!(
            reg.get("desk-1").unwrap().device_name,
            "Fedora Studio Renamed"
        );

        // Stale timeout removes desk-2 (last seen at t0) while desk-1 (seen at t0+5s) remains
        let removed = reg.prune_stale(Duration::from_secs(10), t0 + Duration::from_secs(12));
        assert_eq!(removed, vec!["desk-2".to_string()]);
        assert_eq!(reg.list().len(), 1);

        // Reconnect restores desk-2 cleanly
        reg.upsert(
            sample_device("desk-2", "Fedora Laptop", [192, 168, 1, 14]),
            None,
            t0 + Duration::from_secs(13),
        );
        assert_eq!(reg.list().len(), 2);
    }

    #[test]
    fn discovery_validates_nonces_and_rate_limits_udp() {
        let mut reg = DiscoveryRegistry::new("local-self".into());
        let t0 = Instant::now();
        reg.register_probe_nonce("abcdef1234567890".into(), t0);

        assert!(reg.validate_probe_nonce("abcdef1234567890", t0 + Duration::from_secs(5)));
        assert!(!reg.validate_probe_nonce("unknown-nonce", t0 + Duration::from_secs(5)));
        assert!(!reg.validate_probe_nonce("abcdef1234567890", t0 + Duration::from_secs(15)));

        let peer_ip = IpAddr::V4(Ipv4Addr::new(192, 168, 1, 50));
        for _ in 0..UDP_RATE_LIMIT_MAX_PER_SEC {
            assert!(reg.check_udp_rate_limit(peer_ip, t0));
        }
        assert!(!reg.check_udp_rate_limit(peer_ip, t0));
    }
}
