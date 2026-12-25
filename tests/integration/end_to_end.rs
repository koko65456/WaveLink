//! End-to-end encrypted audio streaming integration test:
//! Full TCP X25519/Ed25519 handshake -> 6-digit pairing -> SESSION_START ->
//! Opus encoding -> ChaCha20-Poly1305 encrypted UDP transport -> AdaptiveJitterBuffer ->
//! Opus decoding + packet loss PLC + measured latency/jitter/bandwidth metrics!

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::net::TcpListener;
use wavelink_audio::{
    AdaptiveJitterBuffer, AudioDecoder, AudioEncoder, BufferedPacket, JitterPopResult,
};
use wavelink_network::sessions::{
    accept_control_handshake, connect_control_handshake, PairingApprovalCallback,
    PairingCodePromptCallback,
};
use wavelink_network::{DeviceIdentity, TrustedDeviceStore, UdpAudioTransport};
use wavelink_protocol::{
    AudioConfig, AudioStreamId, Capability, LatencyPreset, MessageType, Platform,
    SessionStartAckPayload, SessionStartPayload, StreamMode, AUDIO_FLAG_DISCONTINUITY,
};

#[tokio::test]
async fn full_encrypted_desktop_to_android_and_duplex_streaming_loopback() {
    let desktop_id = DeviceIdentity::generate_ephemeral("Fedora-Workstation");
    let android_id = DeviceIdentity::generate_ephemeral("Android-Phone");
    let desktop_trust = Arc::new(TrustedDeviceStore::in_memory());
    let android_trust = Arc::new(TrustedDeviceStore::in_memory());

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let control_addr = listener.local_addr().unwrap();

    // 1. First-time pairing over authenticated TCP control channel
    let (code_tx, code_rx) = tokio::sync::oneshot::channel::<String>();
    let code_tx = Arc::new(parking_lot::Mutex::new(Some(code_tx)));
    let code_rx = Arc::new(tokio::sync::Mutex::new(Some(code_rx)));

    let d_trust = Arc::clone(&desktop_trust);
    let server_task = tokio::spawn(async move {
        let (sock, peer_addr) = listener.accept().await.unwrap();
        let cb: PairingApprovalCallback = Arc::new(move |challenge, approve| {
            if let Some(tx) = code_tx.lock().take() {
                let _ = tx.send(challenge.pairing_code.clone());
            }
            let _ = approve.send(true);
        });
        accept_control_handshake(
            sock,
            peer_addr,
            &desktop_id,
            vec![Capability::SysCap, Capability::VirtMic, Capability::Duplex],
            &d_trust,
            Some(cb),
        )
        .await
        .unwrap()
    });

    let cli_cb: PairingCodePromptCallback = Arc::new(move |_req, reply| {
        let rx_box = Arc::clone(&code_rx);
        tokio::spawn(async move {
            let code = rx_box.lock().await.take().unwrap().await.ok();
            let _ = reply.send(code);
        });
    });

    let mut android_ctrl = connect_control_handshake(
        control_addr,
        &android_id,
        Platform::Android,
        vec![Capability::Play, Capability::MicCap, Capability::Duplex],
        &android_trust,
        Some(cli_cb),
    )
    .await
    .unwrap();
    let mut desktop_ctrl = server_task.await.unwrap();

    // 2. Bind encrypted UDP audio transports on both endpoints and negotiate SESSION_START
    let audio_cfg = AudioConfig {
        sample_rate: 48_000,
        channels: 2,
        bitrate_bps: 128_000,
        frame_duration_ms: 20,
        preset: LatencyPreset::Balanced,
        custom_buffer_ms: None,
        auto_bitrate: true,
    };

    let android_udp = UdpAudioTransport::bind(
        "127.0.0.1:0",
        &android_ctrl.session_id(),
        android_ctrl.keys.c2s_audio_key,
        android_ctrl.keys.s2c_audio_key,
    )
    .await
    .unwrap();
    let desktop_udp = UdpAudioTransport::bind(
        "127.0.0.1:0",
        &desktop_ctrl.session_id(),
        desktop_ctrl.keys.s2c_audio_key,
        desktop_ctrl.keys.c2s_audio_key,
    )
    .await
    .unwrap();

    let android_udp_port = android_udp.local_port().unwrap();
    let desktop_udp_port = desktop_udp.local_port().unwrap();

    android_ctrl
        .send_encrypted(
            MessageType::SessionStart,
            &SessionStartPayload {
                mode: StreamMode::TwoWay,
                client_udp_port: android_udp_port,
                audio_config: audio_cfg.clone(),
            },
        )
        .await
        .unwrap();

    let start_req: SessionStartPayload = desktop_ctrl
        .recv_encrypted_json(MessageType::SessionStart)
        .await
        .unwrap();
    assert_eq!(start_req.mode, StreamMode::TwoWay);

    desktop_ctrl
        .send_encrypted(
            MessageType::SessionStartAck,
            &SessionStartAckPayload {
                accepted: true,
                mode: StreamMode::TwoWay,
                server_udp_port: desktop_udp_port,
                negotiated_config: audio_cfg.clone(),
                reason: None,
            },
        )
        .await
        .unwrap();

    let start_ack: SessionStartAckPayload = android_ctrl
        .recv_encrypted_json(MessageType::SessionStartAck)
        .await
        .unwrap();
    assert!(start_ack.accepted);

    // 3. Stream 50 real Opus-encoded 20ms stereo frames (1.0 second of 440 Hz tone) Desktop -> Android
    //    AND 50 reverse microphone frames Android -> Desktop, measuring real bandwidth & jitter!
    let mut enc_down = AudioEncoder::new(audio_cfg.clone(), false).unwrap();
    let mut dec_down = AudioDecoder::new(audio_cfg.clone()).unwrap();
    let mut jb_down = AdaptiveJitterBuffer::new(20, LatencyPreset::Balanced, None);

    let mut enc_up = AudioEncoder::new(audio_cfg.clone(), true).unwrap();
    let mut dec_up = AudioDecoder::new(audio_cfg.clone()).unwrap();

    let android_udp_addr: SocketAddr = format!("127.0.0.1:{android_udp_port}").parse().unwrap();
    let desktop_udp_addr: SocketAddr = format!("127.0.0.1:{desktop_udp_port}").parse().unwrap();

    let frames_per_pkt = audio_cfg.pcm_frame_samples_per_channel();
    let mut pcm_frame = vec![0.0f32; frames_per_pkt * 2];
    for i in 0..frames_per_pkt {
        let v = (2.0 * std::f32::consts::PI * 440.0 * i as f32 / 48_000.0).sin() * 0.4;
        pcm_frame[i * 2] = v;
        pcm_frame[i * 2 + 1] = v;
    }

    let start_t = Instant::now();
    let mut decoded_frames = 0usize;
    let mut recovered_frames = 0usize;
    let mut total_energy = 0.0f64;

    let mut drain_one = |jb: &mut AdaptiveJitterBuffer, dec: &mut AudioDecoder| match jb.pop() {
        JitterPopResult::Packet(opus) => {
            let pcm = dec.decode_f32(&opus, false).unwrap();
            total_energy += pcm.iter().map(|&x| (x as f64) * (x as f64)).sum::<f64>();
            decoded_frames += 1;
        }
        JitterPopResult::RecoverWithFec { next_packet } => {
            let pcm = dec.decode_f32(&next_packet, true).unwrap();
            assert_eq!(pcm.len(), pcm_frame.len());
            recovered_frames += 1;
        }
        JitterPopResult::MissingPacketPlc => {
            let pcm = dec.decode_plc_f32().unwrap();
            assert_eq!(pcm.len(), pcm_frame.len());
            recovered_frames += 1;
        }
        JitterPopResult::BufferingUnderrun => {}
    };

    for idx in 0u64..50 {
        let opus_down = enc_down.encode_f32(&pcm_frame).unwrap();
        let flags = if idx == 0 { AUDIO_FLAG_DISCONTINUITY } else { 0 };
        desktop_udp
            .send_audio_to(
                android_udp_addr,
                AudioStreamId::DesktopSystemToAndroid,
                flags,
                idx * 20_000,
                &opus_down,
            )
            .await
            .unwrap();

        let (rx_down, _) = tokio::time::timeout(Duration::from_secs(2), android_udp.recv_audio())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(rx_down.stream_id, AudioStreamId::DesktopSystemToAndroid);

        // Simulate 1 dropped packet at idx == 25 to verify FEC/PLC recovery in real stream
        if idx != 25 {
            jb_down.push(
                BufferedPacket {
                    sequence: rx_down.extended_sequence,
                    timestamp_us: rx_down.timestamp_us,
                    opus_payload: rx_down.opus_payload,
                    discontinuity: (rx_down.flags & AUDIO_FLAG_DISCONTINUITY) != 0,
                },
                Instant::now(),
            );
        }

        // Playout cadence: pop one frame per 20ms tick once primed (idx >= 2)
        if idx >= 2 {
            drain_one(&mut jb_down, &mut dec_down);
        }

        // Reverse direction (Mode B / Mode E): Android Mic -> Desktop
        let opus_up = enc_up.encode_f32(&pcm_frame).unwrap();
        android_udp
            .send_audio_to(
                desktop_udp_addr,
                AudioStreamId::AndroidMicToDesktop,
                flags,
                idx * 20_000,
                &opus_up,
            )
            .await
            .unwrap();
        let (rx_up, _) = tokio::time::timeout(Duration::from_secs(2), desktop_udp.recv_audio())
            .await
            .unwrap()
            .unwrap();
        let dec_mic = dec_up.decode_f32(&rx_up.opus_payload, false).unwrap();
        assert_eq!(dec_mic.len(), pcm_frame.len());
    }

    // Drain remaining buffered frames
    for _ in 0..4 {
        drain_one(&mut jb_down, &mut dec_down);
    }

    let elapsed = start_t.elapsed();
    let d_stats = desktop_udp.stats();
    let a_stats = android_udp.stats();
    assert_eq!(d_stats.packets_sent, 50);
    assert_eq!(a_stats.packets_received, 50);
    assert_eq!(a_stats.packets_rejected_auth, 0);
    assert!(decoded_frames >= 45);
    assert_eq!(recovered_frames, 1, "Dropped packet #25 must trigger FEC/PLC recovery");
    assert!(total_energy > 10.0, "Decoded audio must carry real sine signal energy");
    println!(
        "E2E encrypted duplex 50-frame benchmark: elapsed={:?}, down_bytes={}, up_bytes={}, jitter_us={}",
        elapsed,
        d_stats.bytes_sent,
        a_stats.bytes_sent,
        jb_down.stats().jitter_us
    );
}
