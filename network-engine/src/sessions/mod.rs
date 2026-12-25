//! Authenticated, ChaCha20-Poly1305 encrypted TCP control channel & session negotiation.

use crate::error::{NetworkError, Result};
use crate::security::crypto::{
    compute_pairing_mac, compute_transcript_hash, decrypt_control_payload, derive_session_keys,
    encrypt_control_payload, random_bytes_32, sign_transcript, verify_pairing_mac,
    verify_transcript_signature, EphemeralKeyPair, SessionKeys,
};
use crate::security::identity::DeviceIdentity;
use crate::security::trust::{PairingChallenge, TrustLookup, TrustedDeviceStore};
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use serde::de::DeserializeOwned;
use serde::Serialize;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::oneshot;
use uuid::Uuid;
use wavelink_protocol::{
    AuthenticatePayload, AuthenticateResultPayload, Capability, ControlFrame, ControlHeader,
    ErrorPayload, HelloAckPayload, HelloPayload, MessageType, PairRequestPayload,
    PairResponsePayload, Platform, WireErrorCode, AEAD_TAG_LEN, CONTROL_HEADER_LEN, FLAG_ENCRYPTED,
    PROTOCOL_VERSION,
};

const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(15);
const PAIRING_WAIT_TIMEOUT: Duration = Duration::from_secs(65);

/// Metadata about an authenticated remote peer after handshake succeeds.
#[derive(Debug, Clone)]
pub struct AuthenticatedPeer {
    pub device_id: String,
    pub device_name: String,
    pub platform: Platform,
    pub app_version: String,
    pub capabilities: Vec<Capability>,
    pub identity_pubkey: [u8; 32],
    pub remote_addr: SocketAddr,
    pub session_id: [u8; 16],
    pub session_id_hex: String,
    pub newly_paired: bool,
}

/// Server-side callback invoked when an unknown peer requests pairing.
/// The UI displays `challenge.pairing_code` and `challenge.peer_name` and resolves the oneshot with `true` (approve) or `false` (reject).
pub type PairingApprovalCallback =
    Arc<dyn Fn(PairingChallenge, oneshot::Sender<bool>) + Send + Sync>;

/// Client-side callback invoked when the server requires entering/confirming the 6-digit pairing code.
pub type PairingCodePromptCallback =
    Arc<dyn Fn(PairRequestPayload, oneshot::Sender<Option<String>>) + Send + Sync>;

/// Encrypted bidirectional TCP control connection with strict monotonic sequence enforcement.
pub struct EncryptedControlConnection {
    stream: TcpStream,
    session_id: [u8; 16],
    send_key: [u8; 32],
    recv_key: [u8; 32],
    send_seq: u64,
    last_recv_seq: u64,
    pub keys: SessionKeys,
    pub peer: AuthenticatedPeer,
}

impl EncryptedControlConnection {
    pub fn peer_addr(&self) -> SocketAddr {
        self.peer.remote_addr
    }

    pub fn session_id(&self) -> [u8; 16] {
        self.session_id
    }

    /// Sends an authenticated encrypted control JSON message.
    pub async fn send_encrypted<T: Serialize>(
        &mut self,
        msg_type: MessageType,
        payload: &T,
    ) -> Result<()> {
        let json = serde_json::to_vec(payload)?;
        self.send_seq = self.send_seq.checked_add(1).ok_or_else(|| {
            NetworkError::Crypto("control send sequence exhausted".into())
        })?;
        let header = ControlHeader {
            version: PROTOCOL_VERSION,
            msg_type,
            flags: FLAG_ENCRYPTED,
            session_id: self.session_id,
            sequence: self.send_seq,
            payload_len: (json.len() + AEAD_TAG_LEN) as u32,
        };
        let ct = encrypt_control_payload(&self.send_key, &header, &json)?;
        let frame = ControlFrame {
            header,
            payload: ct,
        };
        write_frame(&mut self.stream, &frame).await
    }

    /// Receives, validates anti-replay sequence, decrypts, and returns `(MessageType, plaintext JSON bytes)`.
    pub async fn recv_encrypted(&mut self) -> Result<(MessageType, Vec<u8>)> {
        let frame = read_frame(&mut self.stream).await?;
        if !frame.header.is_encrypted() {
            if frame.header.msg_type == MessageType::Error {
                if let Ok(err) = serde_json::from_slice::<ErrorPayload>(&frame.payload) {
                    return Err(NetworkError::RemoteError {
                        code: err.code,
                        message: err.message,
                    });
                }
            }
            return Err(NetworkError::Unauthorized(
                "received unencrypted frame on authenticated control channel".into(),
            ));
        }
        if frame.header.session_id != self.session_id {
            return Err(NetworkError::Unauthorized("session_id mismatch".into()));
        }
        if frame.header.sequence <= self.last_recv_seq {
            return Err(NetworkError::ReplayDetected {
                sequence: frame.header.sequence,
            });
        }
        let plaintext = decrypt_control_payload(&self.recv_key, &frame.header, &frame.payload)?;
        self.last_recv_seq = frame.header.sequence;
        Ok((frame.header.msg_type, plaintext))
    }

    pub async fn recv_encrypted_json<T: DeserializeOwned>(
        &mut self,
        expected: MessageType,
    ) -> Result<T> {
        let (msg_type, bytes) = self.recv_encrypted().await?;
        if msg_type == MessageType::Error {
            let err: ErrorPayload = serde_json::from_slice(&bytes)?;
            return Err(NetworkError::RemoteError {
                code: err.code,
                message: err.message,
            });
        }
        if msg_type != expected {
            return Err(NetworkError::Unauthorized(format!(
                "unexpected control message {msg_type:?}, expected {expected:?}"
            )));
        }
        Ok(serde_json::from_slice(&bytes)?)
    }

    pub async fn send_error(&mut self, code: WireErrorCode, message: impl Into<String>) {
        let _ = self
            .send_encrypted(
                MessageType::Error,
                &ErrorPayload {
                    code,
                    message: message.into(),
                },
            )
            .await;
    }

    pub fn into_inner(self) -> TcpStream {
        self.stream
    }
}

/// Performs the server-side WaveLink v1 authenticated handshake & optional pairing flow.
pub async fn accept_control_handshake(
    mut stream: TcpStream,
    remote_addr: SocketAddr,
    identity: &DeviceIdentity,
    capabilities: Vec<Capability>,
    trust_store: &TrustedDeviceStore,
    on_pairing: Option<PairingApprovalCallback>,
) -> Result<EncryptedControlConnection> {
    let peer_ip_key = remote_addr.ip().to_string();
    if let Err(e) = trust_store.check_rate_limit(&peer_ip_key, 15, Duration::from_secs(60)) {
        let _ = write_plaintext_error(
            &mut stream,
            WireErrorCode::RateLimited,
            "Too many connection attempts. Please wait a minute.",
        )
        .await;
        return Err(e);
    }

    // 1. Read HELLO
    let hello_frame = tokio::time::timeout(HANDSHAKE_TIMEOUT, read_frame(&mut stream))
        .await
        .map_err(|_| NetworkError::Timeout)??;
    if hello_frame.header.msg_type != MessageType::Hello {
        let _ = write_plaintext_error(
            &mut stream,
            WireErrorCode::MalformedPacket,
            "Expected HELLO frame",
        )
        .await;
        return Err(NetworkError::Unauthorized("expected HELLO".into()));
    }
    let hello: HelloPayload = serde_json::from_slice(&hello_frame.payload)?;
    if hello.protocol_version != PROTOCOL_VERSION {
        let _ = write_plaintext_error(
            &mut stream,
            WireErrorCode::ProtocolMismatch,
            "Incompatible WaveLink protocol version",
        )
        .await;
        return Err(NetworkError::Unauthorized("protocol version mismatch".into()));
    }

    let client_id_pub = decode_32(&hello.identity_pubkey_b64, "client identity_pubkey")?;
    let client_eph_pub = decode_32(&hello.ephemeral_pubkey_b64, "client ephemeral_pubkey")?;
    let client_nonce = decode_32(&hello.nonce_b64, "client nonce")?;

    // Evaluate trust before deciding whether pairing is required
    let trust_lookup = trust_store.evaluate_peer(&hello.device_id, &client_id_pub);
    match &trust_lookup {
        TrustLookup::Revoked => {
            let _ = write_plaintext_error(
                &mut stream,
                WireErrorCode::DeviceRevoked,
                "This device's access has been revoked on the desktop. Remove the revocation or re-pair.",
            )
            .await;
            return Err(NetworkError::DeviceRevoked {
                device_id: hello.device_id,
            });
        }
        TrustLookup::IdentityChanged { .. } => {
            let _ = write_plaintext_error(
                &mut stream,
                WireErrorCode::IdentityChanged,
                "Security identity changed for this device. Remove old trust entry and pair again.",
            )
            .await;
            return Err(NetworkError::IdentityChanged {
                device_id: hello.device_id,
            });
        }
        _ => {}
    }
    let is_trusted = matches!(trust_lookup, TrustLookup::Trusted { .. });

    // 2. Generate server ephemeral keypair, nonce, session_id, and send HELLO_ACK
    let server_eph = EphemeralKeyPair::generate();
    let server_nonce = random_bytes_32();
    let session_uuid = Uuid::new_v4();
    let session_id = *session_uuid.as_bytes();
    let session_id_hex = hex::encode(session_id);

    let hello_ack = HelloAckPayload {
        device_id: identity.device_id.clone(),
        device_name: identity.device_name.clone(),
        platform: Platform::current_desktop(),
        app_version: env!("CARGO_PKG_VERSION").to_string(),
        protocol_version: PROTOCOL_VERSION,
        capabilities,
        identity_pubkey_b64: identity.public_key_b64(),
        ephemeral_pubkey_b64: B64.encode(server_eph.public_bytes()),
        nonce_b64: B64.encode(server_nonce),
        session_id_hex: session_id_hex.clone(),
        trusted: is_trusted,
        pairing_required: !is_trusted,
    };
    let ack_frame = ControlFrame::new(
        MessageType::HelloAck,
        0,
        session_id,
        1,
        serde_json::to_vec(&hello_ack)?,
    )?;
    write_frame(&mut stream, &ack_frame).await?;

    // 3. Derive directional session keys via X25519 + HKDF-SHA256
    let shared_secret = server_eph.diffie_hellman(&client_eph_pub)?;
    let transcript_hash = compute_transcript_hash(
        &hello.device_id,
        &identity.device_id,
        &client_id_pub,
        &identity.public_key_bytes(),
        &client_eph_pub,
        &server_eph.public_bytes(),
        &client_nonce,
        &server_nonce,
        &session_id,
    );
    let keys = derive_session_keys(&shared_secret, transcript_hash)?;

    let mut conn = EncryptedControlConnection {
        stream,
        session_id,
        send_key: keys.s2c_control_key,
        recv_key: keys.c2s_control_key,
        send_seq: 1,
        last_recv_seq: 1,
        keys,
        peer: AuthenticatedPeer {
            device_id: hello.device_id.clone(),
            device_name: hello.device_name.clone(),
            platform: hello.platform,
            app_version: hello.app_version,
            capabilities: hello.capabilities,
            identity_pubkey: client_id_pub,
            remote_addr,
            session_id,
            session_id_hex: session_id_hex.clone(),
            newly_paired: false,
        },
    };

    // 4. Mutual encrypted Ed25519 identity signature verification
    let client_auth: AuthenticatePayload = tokio::time::timeout(
        HANDSHAKE_TIMEOUT,
        conn.recv_encrypted_json(MessageType::Authenticate),
    )
    .await
    .map_err(|_| NetworkError::Timeout)??;
    let client_sig = decode_64(&client_auth.signature_b64, "client auth signature")?;
    if let Err(e) = verify_transcript_signature(&client_id_pub, true, &conn.keys.transcript_hash, &client_sig) {
        conn.send_error(WireErrorCode::Unauthorized, "Invalid client identity signature")
            .await;
        return Err(e);
    }

    let server_sig = sign_transcript(identity.signing_key(), false, &conn.keys.transcript_hash);
    conn.send_encrypted(
        MessageType::Authenticate,
        &AuthenticatePayload {
            signature_b64: B64.encode(server_sig),
        },
    )
    .await?;

    // 5. If untrusted, run explicit 6-digit pairing verification (never silently authorize!)
    if !is_trusted {
        let Some(callback) = on_pairing else {
            conn.send_error(
                WireErrorCode::PairingRequired,
                "Pairing is required and no approval handler is active on desktop",
            )
            .await;
            return Err(NetworkError::Unauthorized("untrusted peer rejected".into()));
        };

        let mut challenge = PairingChallenge::new(
            session_id_hex.clone(),
            hello.device_id.clone(),
            hello.device_name.clone(),
            hello.platform,
            client_id_pub,
            conn.keys.sas_code.clone(),
        );

        let (approve_tx, mut approve_rx) = oneshot::channel::<bool>();
        callback(challenge.clone(), approve_tx);

        conn.send_encrypted(
            MessageType::PairRequest,
            &PairRequestPayload {
                expires_in_secs: challenge.remaining_secs(),
                sas_code: conn.keys.sas_code.clone(),
                peer_name: identity.device_name.clone(),
                code_required: true,
            },
        )
        .await?;

        // Allow up to MAX_PAIRING_ATTEMPTS within PAIRING_CODE_TTL_SECS
        loop {
            if challenge.is_expired() {
                conn.send_error(WireErrorCode::PairingExpired, "Pairing code expired")
                    .await;
                return Err(NetworkError::PairingExpired);
            }
            let pair_resp: PairResponsePayload = tokio::time::timeout(
                PAIRING_WAIT_TIMEOUT,
                conn.recv_encrypted_json(MessageType::PairResponse),
            )
            .await
            .map_err(|_| NetworkError::PairingExpired)??;

            if challenge.is_expired() {
                conn.send_error(WireErrorCode::PairingExpired, "Pairing code expired")
                    .await;
                return Err(NetworkError::PairingExpired);
            }

            if !pair_resp.accepted {
                conn.send_error(WireErrorCode::PairingFailed, "Pairing declined by peer")
                    .await;
                return Err(NetworkError::PairingFailed("declined by client".into()));
            }

            let provided_mac = B64
                .decode(&pair_resp.code_mac_b64)
                .map_err(|_| NetworkError::PairingFailed("malformed pairing MAC".into()))?;
            let mac_ok = verify_pairing_mac(
                &conn.keys.pairing_mac_key,
                &challenge.pairing_code,
                &conn.keys.transcript_hash,
                &provided_mac,
            );

            if !mac_ok {
                let locked = challenge.record_failure();
                conn.send_error(
                    WireErrorCode::PairingFailed,
                    if locked {
                        "Invalid pairing code (maximum attempts exceeded)"
                    } else {
                        "Invalid pairing code"
                    },
                )
                .await;
                if locked {
                    return Err(NetworkError::PairingFailed(
                        "invalid pairing code — locked out".into(),
                    ));
                }
                return Err(NetworkError::PairingFailed("invalid pairing code".into()));
            }

            // Wait for local desktop user confirmation
            let approved = tokio::time::timeout(PAIRING_WAIT_TIMEOUT, &mut approve_rx)
                .await
                .map_err(|_| NetworkError::PairingExpired)?
                .unwrap_or(false);

            if !approved {
                conn.send_error(
                    WireErrorCode::PairingFailed,
                    "Pairing was declined on the desktop",
                )
                .await;
                return Err(NetworkError::PairingFailed("declined locally".into()));
            }

            // Both sides verified! Persist trusted device.
            trust_store.trust_device(
                hello.device_id.clone(),
                hello.device_name.clone(),
                hello.platform,
                &client_id_pub,
                true,
            )?;
            conn.peer.newly_paired = true;
            break;
        }
    } else {
        let _ = trust_store.mark_connected(&hello.device_id);
    }

    // 6. Send AUTHENTICATE_RESULT
    conn.send_encrypted(
        MessageType::AuthenticateResult,
        &AuthenticateResultPayload {
            authenticated: true,
            status: if conn.peer.newly_paired {
                "paired".into()
            } else {
                "trusted".into()
            },
            reason: None,
        },
    )
    .await?;

    Ok(conn)
}

/// Performs the client-side WaveLink v1 authenticated handshake & optional pairing verification.
pub async fn connect_control_handshake(
    addr: SocketAddr,
    identity: &DeviceIdentity,
    platform: Platform,
    capabilities: Vec<Capability>,
    trust_store: &TrustedDeviceStore,
    on_pairing_prompt: Option<PairingCodePromptCallback>,
) -> Result<EncryptedControlConnection> {
    let mut stream = tokio::time::timeout(HANDSHAKE_TIMEOUT, TcpStream::connect(addr))
        .await
        .map_err(|_| NetworkError::Timeout)??;
    let _ = stream.set_nodelay(true);

    let client_eph = EphemeralKeyPair::generate();
    let client_nonce = random_bytes_32();

    let hello = HelloPayload {
        device_id: identity.device_id.clone(),
        device_name: identity.device_name.clone(),
        platform,
        app_version: env!("CARGO_PKG_VERSION").to_string(),
        protocol_version: PROTOCOL_VERSION,
        capabilities,
        identity_pubkey_b64: identity.public_key_b64(),
        ephemeral_pubkey_b64: B64.encode(client_eph.public_bytes()),
        nonce_b64: B64.encode(client_nonce),
    };
    let hello_frame = ControlFrame::new(
        MessageType::Hello,
        0,
        [0u8; 16],
        1,
        serde_json::to_vec(&hello)?,
    )?;
    write_frame(&mut stream, &hello_frame).await?;

    // Read HELLO_ACK (or plaintext ERROR)
    let ack_frame = tokio::time::timeout(HANDSHAKE_TIMEOUT, read_frame(&mut stream))
        .await
        .map_err(|_| NetworkError::Timeout)??;
    if ack_frame.header.msg_type == MessageType::Error {
        let err: ErrorPayload = serde_json::from_slice(&ack_frame.payload)?;
        return Err(NetworkError::RemoteError {
            code: err.code,
            message: err.message,
        });
    }
    if ack_frame.header.msg_type != MessageType::HelloAck {
        return Err(NetworkError::Unauthorized("expected HELLO_ACK".into()));
    }
    let ack: HelloAckPayload = serde_json::from_slice(&ack_frame.payload)?;
    if ack.protocol_version != PROTOCOL_VERSION {
        return Err(NetworkError::Unauthorized("server protocol mismatch".into()));
    }

    let server_id_pub = decode_32(&ack.identity_pubkey_b64, "server identity_pubkey")?;
    let server_eph_pub = decode_32(&ack.ephemeral_pubkey_b64, "server ephemeral_pubkey")?;
    let server_nonce = decode_32(&ack.nonce_b64, "server nonce")?;
    let session_id = decode_hex_16(&ack.session_id_hex)?;

    // Verify server identity against local trust store (protect against MITM key substitution)
    if let TrustLookup::IdentityChanged { .. } =
        trust_store.evaluate_peer(&ack.device_id, &server_id_pub)
    {
        return Err(NetworkError::IdentityChanged {
            device_id: ack.device_id,
        });
    }

    let shared_secret = client_eph.diffie_hellman(&server_eph_pub)?;
    let transcript_hash = compute_transcript_hash(
        &identity.device_id,
        &ack.device_id,
        &identity.public_key_bytes(),
        &server_id_pub,
        &client_eph.public_bytes(),
        &server_eph_pub,
        &client_nonce,
        &server_nonce,
        &session_id,
    );
    let keys = derive_session_keys(&shared_secret, transcript_hash)?;

    let mut conn = EncryptedControlConnection {
        stream,
        session_id,
        send_key: keys.c2s_control_key,
        recv_key: keys.s2c_control_key,
        send_seq: 1,
        last_recv_seq: 1,
        keys,
        peer: AuthenticatedPeer {
            device_id: ack.device_id.clone(),
            device_name: ack.device_name.clone(),
            platform: ack.platform,
            app_version: ack.app_version,
            capabilities: ack.capabilities,
            identity_pubkey: server_id_pub,
            remote_addr: addr,
            session_id,
            session_id_hex: ack.session_id_hex,
            newly_paired: false,
        },
    };

    // Send client Ed25519 signature and verify server Ed25519 signature
    let client_sig = sign_transcript(identity.signing_key(), true, &conn.keys.transcript_hash);
    conn.send_encrypted(
        MessageType::Authenticate,
        &AuthenticatePayload {
            signature_b64: B64.encode(client_sig),
        },
    )
    .await?;

    let server_auth: AuthenticatePayload = tokio::time::timeout(
        HANDSHAKE_TIMEOUT,
        conn.recv_encrypted_json(MessageType::Authenticate),
    )
    .await
    .map_err(|_| NetworkError::Timeout)??;
    let server_sig = decode_64(&server_auth.signature_b64, "server auth signature")?;
    verify_transcript_signature(&server_id_pub, false, &conn.keys.transcript_hash, &server_sig)?;

    // Receive either PairRequest or AuthenticateResult
    let (next_type, next_bytes) = tokio::time::timeout(HANDSHAKE_TIMEOUT, conn.recv_encrypted())
        .await
        .map_err(|_| NetworkError::Timeout)??;

    let result: AuthenticateResultPayload = match next_type {
        MessageType::PairRequest => {
            let pair_req: PairRequestPayload = serde_json::from_slice(&next_bytes)?;
            let Some(prompt_cb) = on_pairing_prompt else {
                return Err(NetworkError::PairingFailed(
                    "pairing required but no pairing handler supplied".into(),
                ));
            };
            let (code_tx, code_rx) = oneshot::channel::<Option<String>>();
            prompt_cb(pair_req, code_tx);
            let maybe_code = tokio::time::timeout(PAIRING_WAIT_TIMEOUT, code_rx)
                .await
                .map_err(|_| NetworkError::PairingExpired)?
                .unwrap_or(None);

            match maybe_code {
                Some(code) => {
                    let mac = compute_pairing_mac(
                        &conn.keys.pairing_mac_key,
                        &code,
                        &conn.keys.transcript_hash,
                    );
                    conn.send_encrypted(
                        MessageType::PairResponse,
                        &PairResponsePayload {
                            accepted: true,
                            code_mac_b64: B64.encode(mac),
                        },
                    )
                    .await?;
                }
                None => {
                    conn.send_encrypted(
                        MessageType::PairResponse,
                        &PairResponsePayload {
                            accepted: false,
                            code_mac_b64: String::new(),
                        },
                    )
                    .await?;
                    return Err(NetworkError::PairingFailed("cancelled by user".into()));
                }
            }

            conn.peer.newly_paired = true;
            tokio::time::timeout(
                PAIRING_WAIT_TIMEOUT,
                conn.recv_encrypted_json(MessageType::AuthenticateResult),
            )
            .await
            .map_err(|_| NetworkError::Timeout)??
        }
        MessageType::AuthenticateResult => serde_json::from_slice(&next_bytes)?,
        MessageType::Error => {
            let err: ErrorPayload = serde_json::from_slice(&next_bytes)?;
            return Err(NetworkError::RemoteError {
                code: err.code,
                message: err.message,
            });
        }
        other => {
            return Err(NetworkError::Unauthorized(format!(
                "unexpected handshake message {other:?}"
            )));
        }
    };

    if !result.authenticated {
        return Err(NetworkError::Unauthorized(
            result.reason.unwrap_or_else(|| result.status),
        ));
    }

    if conn.peer.newly_paired {
        trust_store.trust_device(
            conn.peer.device_id.clone(),
            conn.peer.device_name.clone(),
            conn.peer.platform,
            &server_id_pub,
            true,
        )?;
    } else {
        let _ = trust_store.mark_connected(&conn.peer.device_id);
    }

    Ok(conn)
}

async fn write_frame(stream: &mut TcpStream, frame: &ControlFrame) -> Result<()> {
    let encoded = frame.encode();
    stream.write_all(&encoded).await?;
    stream.flush().await?;
    Ok(())
}

async fn read_frame(stream: &mut TcpStream) -> Result<ControlFrame> {
    let mut hdr_buf = [0u8; CONTROL_HEADER_LEN];
    stream.read_exact(&mut hdr_buf).await?;
    let header = ControlHeader::from_bytes(&hdr_buf)?;
    let mut payload = vec![0u8; header.payload_len as usize];
    if !payload.is_empty() {
        stream.read_exact(&mut payload).await?;
    }
    Ok(ControlFrame { header, payload })
}

async fn write_plaintext_error(
    stream: &mut TcpStream,
    code: WireErrorCode,
    message: &str,
) -> Result<()> {
    let payload = serde_json::to_vec(&ErrorPayload {
        code,
        message: message.to_string(),
    })?;
    let frame = ControlFrame::new(MessageType::Error, 0, [0u8; 16], 0, payload)?;
    write_frame(stream, &frame).await
}

fn decode_32(b64: &str, field: &str) -> Result<[u8; 32]> {
    let bytes = B64
        .decode(b64)
        .map_err(|e| NetworkError::Crypto(format!("invalid base64 for {field}: {e}")))?;
    bytes
        .try_into()
        .map_err(|_| NetworkError::Crypto(format!("{field} must be 32 bytes")))
}

fn decode_64(b64: &str, field: &str) -> Result<[u8; 64]> {
    let bytes = B64
        .decode(b64)
        .map_err(|e| NetworkError::Crypto(format!("invalid base64 for {field}: {e}")))?;
    bytes
        .try_into()
        .map_err(|_| NetworkError::Crypto(format!("{field} must be 64 bytes")))
}

fn decode_hex_16(hex_str: &str) -> Result<[u8; 16]> {
    let bytes = hex::decode(hex_str)
        .map_err(|e| NetworkError::Crypto(format!("invalid hex session_id: {e}")))?;
    bytes
        .try_into()
        .map_err(|_| NetworkError::Crypto("session_id must be 16 bytes".into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;
    use wavelink_protocol::PingPayload;

    #[tokio::test]
    async fn full_pairing_reconnect_invalid_code_and_revocation_flow() {
        let server_id = DeviceIdentity::generate_ephemeral("Fedora-Desktop");
        let client_id = DeviceIdentity::generate_ephemeral("Android-Phone");
        let server_trust = Arc::new(TrustedDeviceStore::in_memory());
        let client_trust = Arc::new(TrustedDeviceStore::in_memory());

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        // 1. Test INVALID pairing code rejection
        let (code_tx, code_rx) = tokio::sync::oneshot::channel::<String>();
        let code_tx = Arc::new(parking_lot::Mutex::new(Some(code_tx)));
        let srv_trust_1 = Arc::clone(&server_trust);
        let srv_id_1 = DeviceIdentity::generate_ephemeral("Fedora-Temp");
        let srv_handle = tokio::spawn({
            let code_tx = Arc::clone(&code_tx);
            async move {
                let (sock, peer_addr) = listener.accept().await.unwrap();
                let cb: PairingApprovalCallback = Arc::new(move |challenge, approve| {
                    if let Some(tx) = code_tx.lock().take() {
                        let _ = tx.send(challenge.pairing_code.clone());
                    }
                    let _ = approve.send(true);
                });
                let res = accept_control_handshake(
                    sock,
                    peer_addr,
                    &srv_id_1,
                    vec![Capability::SysCap],
                    &srv_trust_1,
                    Some(cb),
                )
                .await;
                (res, listener)
            }
        });

        let wrong_cb: PairingCodePromptCallback = Arc::new(|_req, reply| {
            let _ = reply.send(Some("999999".to_string()));
        });
        let client_err = connect_control_handshake(
            addr,
            &client_id,
            Platform::Android,
            vec![Capability::Play],
            &client_trust,
            Some(wrong_cb),
        )
        .await;
        let _ = code_rx.await;
        assert!(client_err.is_err());
        let (srv_res, listener) = srv_handle.await.unwrap();
        assert!(srv_res.is_err());

        // 2. Test VALID pairing code -> succeeds and persists trust on both sides
        let shared_code = Arc::new(parking_lot::Mutex::new(None::<String>));
        let shared_code_srv = Arc::clone(&shared_code);
        let srv_trust_2 = Arc::clone(&server_trust);
        let srv_id_2_bytes = server_id.signing_key().to_bytes();
        let _ = srv_id_2_bytes;

        let (notify_tx, notify_rx) = tokio::sync::oneshot::channel::<String>();
        let notify_tx = Arc::new(parking_lot::Mutex::new(Some(notify_tx)));

        let srv_fut = async {
            let (sock, peer_addr) = listener.accept().await.unwrap();
            let cb: PairingApprovalCallback = Arc::new(move |challenge, approve| {
                *shared_code_srv.lock() = Some(challenge.pairing_code.clone());
                if let Some(tx) = notify_tx.lock().take() {
                    let _ = tx.send(challenge.pairing_code.clone());
                }
                let _ = approve.send(true);
            });
            accept_control_handshake(
                sock,
                peer_addr,
                &server_id,
                vec![Capability::SysCap, Capability::Play],
                &srv_trust_2,
                Some(cb),
            )
            .await
        };

        let notify_rx = Arc::new(tokio::sync::Mutex::new(Some(notify_rx)));
        let cli_cb: PairingCodePromptCallback = Arc::new(move |_req, reply| {
            let rx_holder = Arc::clone(&notify_rx);
            tokio::spawn(async move {
                if let Some(rx) = rx_holder.lock().await.take() {
                    let code = rx.await.ok();
                    let _ = reply.send(code);
                }
            });
        });

        let cli_fut = connect_control_handshake(
            addr,
            &client_id,
            Platform::Android,
            vec![Capability::Play, Capability::MicCap],
            &client_trust,
            Some(cli_cb),
        );

        let (srv_conn, cli_conn) = tokio::join!(srv_fut, cli_fut);
        let mut srv_conn = srv_conn.unwrap();
        let mut cli_conn = cli_conn.unwrap();
        assert!(srv_conn.peer.newly_paired);
        assert!(cli_conn.peer.newly_paired);

        // Encrypted PING exchange after auth
        cli_conn
            .send_encrypted(
                MessageType::Ping,
                &PingPayload {
                    ping_id: 7,
                    client_timestamp_us: 12345,
                },
            )
            .await
            .unwrap();
        let ping: PingPayload = srv_conn
            .recv_encrypted_json(MessageType::Ping)
            .await
            .unwrap();
        assert_eq!(ping.ping_id, 7);

        // 3. Reconnect with NO pairing callback -> succeeds automatically because trusted!
        drop(srv_conn);
        drop(cli_conn);
        let srv_fut2 = async {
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
        let cli_fut2 = connect_control_handshake(
            addr,
            &client_id,
            Platform::Android,
            vec![Capability::Play],
            &client_trust,
            None,
        );
        let (srv2, cli2) = tokio::join!(srv_fut2, cli_fut2);
        assert!(!srv2.unwrap().peer.newly_paired);
        assert!(!cli2.unwrap().peer.newly_paired);

        // 4. Revoke client on server -> reconnect MUST fail with DeviceRevoked!
        server_trust.revoke(&client_id.device_id).unwrap();
        let srv_fut3 = async {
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
        let cli_fut3 = connect_control_handshake(
            addr,
            &client_id,
            Platform::Android,
            vec![Capability::Play],
            &client_trust,
            None,
        );
        let (srv3, cli3) = tokio::join!(srv_fut3, cli_fut3);
        assert!(matches!(srv3, Err(NetworkError::DeviceRevoked { .. })));
        assert!(matches!(
            cli3,
            Err(NetworkError::RemoteError {
                code: WireErrorCode::DeviceRevoked,
                ..
            })
        ));
    }
}
