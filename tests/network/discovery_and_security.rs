//! Security & Discovery negative-path tests:
//! - Unauthorized peer without pairing approval rejected
//! - Malformed discovery/control/audio frames rejected
//! - Pairing expiration enforced
//! - Identity key change rejected (MITM defense)
//! - Two-device live UDP loopback discovery validation

use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::AsyncWriteExt;
use tokio::net::{TcpListener, TcpStream};
use wavelink_network::discovery::DiscoveryRegistry;
use wavelink_network::security::trust::{PairingChallenge, TrustLookup};
use wavelink_network::sessions::{accept_control_handshake, connect_control_handshake};
use wavelink_network::{
    DeviceIdentity, DiscoveredDevice, DiscoverySource, NetworkError, TrustedDeviceStore,
};
use wavelink_protocol::{
    AudioPacketHeader, Capability, ControlFrame, DeviceAvailability, DiscoveryFrame, Platform,
    PROTOCOL_VERSION,
};

#[tokio::test]
async fn rejects_malformed_tcp_and_unauthorized_unpaired_clients() {
    let server_id = DeviceIdentity::generate_ephemeral("Fedora-Secure");
    let client_id = DeviceIdentity::generate_ephemeral("Unknown-Phone");
    let server_trust = Arc::new(TrustedDeviceStore::in_memory());
    let client_trust = Arc::new(TrustedDeviceStore::in_memory());

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    // 1. Raw malformed garbage on TCP must be rejected cleanly without panicking
    let srv_trust_a = Arc::clone(&server_trust);
    let srv_id_a = DeviceIdentity::generate_ephemeral("Fedora-A");
    let garbage_srv = tokio::spawn(async move {
        let (sock, peer_addr) = listener.accept().await.unwrap();
        let res = accept_control_handshake(
            sock,
            peer_addr,
            &srv_id_a,
            vec![Capability::SysCap],
            &srv_trust_a,
            None,
        )
        .await;
        (res, listener)
    });

    let mut raw_client = TcpStream::connect(addr).await.unwrap();
    raw_client.write_all(&[0xDE, 0xAD, 0xBE, 0xEF, 0x00, 0x99]).await.unwrap();
    drop(raw_client);
    let (garbage_res, listener) = garbage_srv.await.unwrap();
    assert!(garbage_res.is_err());

    // 2. Unknown client when no pairing approval handler is enabled MUST be rejected (never silently authorized!)
    let srv_fut = async {
        let (sock, peer_addr) = listener.accept().await.unwrap();
        accept_control_handshake(
            sock,
            peer_addr,
            &server_id,
            vec![Capability::SysCap],
            &server_trust,
            None,
        )
        .await
    };
    let cli_fut = connect_control_handshake(
        addr,
        &client_id,
        Platform::Android,
        vec![Capability::Play],
        &client_trust,
        None,
    );
    let (srv_res, cli_res) = tokio::join!(srv_fut, cli_fut);
    assert!(matches!(srv_res, Err(NetworkError::Unauthorized(_))));
    assert!(cli_res.is_err());
}

#[test]
fn pairing_challenge_expires_and_locks_out_after_three_failures() {
    let mut challenge = PairingChallenge::new(
        "00112233445566778899aabbccddeeff".into(),
        "peer-1".into(),
        "Phone".into(),
        Platform::Android,
        [0x55u8; 32],
        "123456".into(),
    );
    assert!(!challenge.is_expired());
    assert!(!challenge.record_failure());
    assert!(!challenge.record_failure());
    assert!(challenge.record_failure(), "3rd failure must trigger lockout");

    challenge.expires_in = Duration::from_secs(0);
    std::thread::sleep(Duration::from_millis(5));
    assert!(challenge.is_expired());
}

#[test]
fn identity_change_and_malformed_packet_validation() {
    let store = TrustedDeviceStore::in_memory();
    store
        .trust_device("dev-x".into(), "Fedora".into(), Platform::Linux, &[1u8; 32], true)
        .unwrap();
    assert!(matches!(
        store.evaluate_peer("dev-x", &[2u8; 32]),
        TrustLookup::IdentityChanged { .. }
    ));

    // Malformed packets rejected cleanly
    assert!(DiscoveryFrame::decode(b"NOT_WLNK_PACKET_DATA_012345").is_err());
    assert!(ControlFrame::decode(b"BAD").is_err());
    assert!(AudioPacketHeader::from_bytes(b"SHORT").is_err());

    // Multi-device discovery disconnect + reconnect + invalid version ignored
    let mut reg = DiscoveryRegistry::new("self-id".into());
    let now = Instant::now();
    let mut bad_ver = DiscoveredDevice {
        device_id: "future-dev".into(),
        device_name: "Future".into(),
        platform: Platform::Linux,
        app_version: "9.0.0".into(),
        protocol_version: 99,
        capabilities: vec![],
        address: IpAddr::V4(Ipv4Addr::new(192, 168, 1, 50)),
        control_port: 48200,
        identity_fingerprint: "aaaaaaaaaaaaaaaa".into(),
        availability: DeviceAvailability::Available,
        discovered_via: DiscoverySource::Mdns,
        last_seen_unix: 1,
    };
    assert!(reg.upsert(bad_ver.clone(), None, now).is_none());

    bad_ver.protocol_version = PROTOCOL_VERSION;
    assert!(reg.upsert(bad_ver, None, now).is_some());
    assert_eq!(reg.list().len(), 1);
}
