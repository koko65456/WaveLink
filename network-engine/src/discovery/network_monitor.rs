//! Network interface detection, change monitoring, and LAN health diagnostics.
//! Note: IP addresses are collected strictly for diagnostics and socket binding —
//! users are never asked to type or view IP addresses to connect.

use if_addrs::{get_if_addrs, IfAddr};
use serde::{Deserialize, Serialize};
use std::net::{IpAddr, Ipv4Addr};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectionKind {
    Wifi,
    Ethernet,
    Vpn,
    Other,
    Disconnected,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkInterfaceInfo {
    pub name: String,
    pub kind: ConnectionKind,
    pub ipv4: Ipv4Addr,
    pub netmask: Ipv4Addr,
    pub broadcast: Option<Ipv4Addr>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkStatusSnapshot {
    pub connected: bool,
    pub primary_kind: ConnectionKind,
    pub primary_interface: Option<String>,
    /// Exposed only on the Diagnostics screen.
    pub diagnostic_ipv4: Option<String>,
    pub vpn_detected: bool,
    pub interfaces: Vec<NetworkInterfaceInfo>,
    pub warnings: Vec<String>,
}

/// Inspects active non-loopback IPv4 interfaces on the host.
pub fn inspect_network() -> NetworkStatusSnapshot {
    let mut interfaces = Vec::new();
    let mut vpn_detected = false;

    if let Ok(addrs) = get_if_addrs() {
        for iface in addrs {
            if iface.is_loopback() {
                continue;
            }
            if let IfAddr::V4(v4) = iface.addr {
                let kind = classify_interface(&iface.name);
                if kind == ConnectionKind::Vpn {
                    vpn_detected = true;
                }
                let broadcast = compute_broadcast(v4.ip, v4.netmask);
                interfaces.push(NetworkInterfaceInfo {
                    name: iface.name,
                    kind,
                    ipv4: v4.ip,
                    netmask: v4.netmask,
                    broadcast: Some(broadcast),
                });
            }
        }
    }

    // Prefer non-VPN LAN interface (Ethernet or Wi-Fi) as primary
    let primary = interfaces
        .iter()
        .find(|i| matches!(i.kind, ConnectionKind::Ethernet | ConnectionKind::Wifi))
        .or_else(|| interfaces.iter().find(|i| i.kind != ConnectionKind::Vpn))
        .or_else(|| interfaces.first());

    let mut warnings = Vec::new();
    if primary.is_none() {
        warnings.push(
            "No active Wi-Fi or Ethernet connection detected. Connect to a local network to discover WaveLink devices."
                .into(),
        );
    }
    if vpn_detected {
        warnings.push(
            "An active VPN interface was detected. If nearby devices do not appear, enable LAN/local-network access in your VPN client."
                .into(),
        );
    }

    NetworkStatusSnapshot {
        connected: primary.is_some(),
        primary_kind: primary.map(|i| i.kind).unwrap_or(ConnectionKind::Disconnected),
        primary_interface: primary.map(|i| i.name.clone()),
        diagnostic_ipv4: primary.map(|i| i.ipv4.to_string()),
        vpn_detected,
        interfaces,
        warnings,
    }
}

/// Returns a deterministic fingerprint of active LAN interfaces to detect Wi-Fi reconnects or subnet changes.
pub fn network_state_signature(snap: &NetworkStatusSnapshot) -> String {
    let mut parts: Vec<String> = snap
        .interfaces
        .iter()
        .map(|i| format!("{}:{}/{}", i.name, i.ipv4, i.netmask))
        .collect();
    parts.sort();
    parts.join("|")
}

/// Returns active LAN broadcast targets for controlled UDP fallback discovery.
pub fn lan_broadcast_targets(snap: &NetworkStatusSnapshot) -> Vec<Ipv4Addr> {
    let mut out = Vec::new();
    for iface in &snap.interfaces {
        if iface.kind == ConnectionKind::Vpn {
            continue;
        }
        if let Some(bcast) = iface.broadcast {
            if !out.contains(&bcast) {
                out.push(bcast);
            }
        }
    }
    if out.is_empty() {
        out.push(Ipv4Addr::BROADCAST);
    }
    out
}

/// Checks if two IPv4 addresses belong to the same subnet given a netmask.
pub fn same_subnet(a: Ipv4Addr, b: Ipv4Addr, mask: Ipv4Addr) -> bool {
    let ma = u32::from(a) & u32::from(mask);
    let mb = u32::from(b) & u32::from(mask);
    ma == mb
}

pub fn is_valid_lan_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => !v4.is_loopback() && !v4.is_unspecified() && !v4.is_multicast(),
        IpAddr::V6(v6) => !v6.is_loopback() && !v6.is_unspecified() && !v6.is_multicast(),
    }
}

fn classify_interface(name: &str) -> ConnectionKind {
    let lower = name.to_ascii_lowercase();
    if lower.starts_with("wl")
        || lower.contains("wifi")
        || lower.contains("wi-fi")
        || lower.contains("wlan")
        || lower.contains("wireless")
    {
        ConnectionKind::Wifi
    } else if lower.starts_with("en")
        || lower.starts_with("eth")
        || lower.contains("ethernet")
        || lower.contains("local area")
    {
        ConnectionKind::Ethernet
    } else if lower.starts_with("tun")
        || lower.starts_with("tap")
        || lower.starts_with("wg")
        || lower.contains("wireguard")
        || lower.contains("tailscale")
        || lower.contains("nord")
        || lower.contains("proton")
        || lower.starts_with("utun")
    {
        ConnectionKind::Vpn
    } else {
        ConnectionKind::Other
    }
}

fn compute_broadcast(ip: Ipv4Addr, mask: Ipv4Addr) -> Ipv4Addr {
    let ip_u = u32::from(ip);
    let mask_u = u32::from(mask);
    Ipv4Addr::from(ip_u | !mask_u)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn broadcast_and_subnet_math() {
        let ip = Ipv4Addr::new(192, 168, 1, 13);
        let mask = Ipv4Addr::new(255, 255, 255, 0);
        assert_eq!(compute_broadcast(ip, mask), Ipv4Addr::new(192, 168, 1, 255));
        assert!(same_subnet(ip, Ipv4Addr::new(192, 168, 1, 99), mask));
        assert!(!same_subnet(ip, Ipv4Addr::new(192, 168, 2, 99), mask));
        assert_eq!(classify_interface("wlp2s0"), ConnectionKind::Wifi);
        assert_eq!(classify_interface("enp4s0f0"), ConnectionKind::Ethernet);
        assert_eq!(classify_interface("wg0"), ConnectionKind::Vpn);
    }
}
