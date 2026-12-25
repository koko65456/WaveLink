//! Deterministic cross-platform wire & crypto vector generator/verifier.
//! Ensures Rust Desktop (`wavelink-protocol` + `wavelink-network`) and
//! Android Kotlin (`core:protocol` + `core:security`) agree byte-for-byte.

use ed25519_dalek::SigningKey;
use wavelink_network::security::crypto::{
    compute_pairing_mac, compute_transcript_hash, derive_session_keys, encrypt_audio_packet,
    EphemeralKeyPair,
};
use wavelink_protocol::{AudioPacketHeader, AudioStreamId, PROTOCOL_VERSION};

#[test]
fn deterministic_interop_vector_stability() {
    let client_eph = EphemeralKeyPair::from_secret_bytes([0x11u8; 32]);
    let server_eph = EphemeralKeyPair::from_secret_bytes([0x22u8; 32]);
    let client_id_sk = SigningKey::from_bytes(&[0x33u8; 32]);
    let server_id_sk = SigningKey::from_bytes(&[0x44u8; 32]);
    let client_nonce = [0x55u8; 32];
    let server_nonce = [0x66u8; 32];
    let session_id = [0x77u8; 16];

    let ss = client_eph
        .diffie_hellman(&server_eph.public_bytes())
        .unwrap();
    let th = compute_transcript_hash(
        "android-dev-01",
        "fedora-dev-01",
        &client_id_sk.verifying_key().to_bytes(),
        &server_id_sk.verifying_key().to_bytes(),
        &client_eph.public_bytes(),
        &server_eph.public_bytes(),
        &client_nonce,
        &server_nonce,
        &session_id,
    );
    let keys = derive_session_keys(&ss, th).unwrap();
    let mac = compute_pairing_mac(&keys.pairing_mac_key, "482917", &th);
    let opus = [0xFCu8, 0x10, 0x20, 0x30, 0x40];
    let hdr = AudioPacketHeader {
        version: PROTOCOL_VERSION,
        stream_id: AudioStreamId::DesktopSystemToAndroid,
        flags: 0,
        payload_len: opus.len() as u16,
        session_token: AudioPacketHeader::session_token_from_id(&session_id),
        sequence: 10,
        timestamp_us: 200_000,
    };
    let dgram = encrypt_audio_packet(&keys.s2c_audio_key, &hdr, 10, &opus).unwrap();

    println!("INTEROP_SAS={}", keys.sas_code);
    println!("INTEROP_TH={}", hex_encode(&th));
    println!("INTEROP_S2C_AUDIO={}", hex_encode(&keys.s2c_audio_key));
    println!("INTEROP_PAIR_MAC={}", hex_encode(&mac));
    println!("INTEROP_AUDIO_DGRAM={}", hex_encode(&dgram));
}

fn hex_encode(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
