//! Audio engine stress & real PipeWire integration tests on Linux Fedora.

use std::sync::Arc;
use std::time::Instant;
use wavelink_audio::{
    AudioCapture, AudioDecoder, AudioDeviceManager, AudioEncoder, AudioMetrics, AudioPlaybackSink,
    CaptureRequest, CaptureSourceKind, PipeWireVirtualMic,
};
use wavelink_protocol::{AudioConfig, LatencyPreset};

#[test]
fn sustained_opus_encode_decode_throughput_benchmark() {
    let cfg = AudioConfig {
        sample_rate: 48_000,
        channels: 2,
        bitrate_bps: 192_000,
        frame_duration_ms: 20,
        preset: LatencyPreset::LowLatency,
        custom_buffer_ms: None,
        auto_bitrate: false,
    };
    let mut enc = AudioEncoder::new(cfg.clone(), false).unwrap();
    let mut dec = AudioDecoder::new(cfg.clone()).unwrap();

    let n_samples = cfg.pcm_frame_samples_per_channel() * 2;
    let mut pcm = vec![0.0f32; n_samples];
    for i in 0..cfg.pcm_frame_samples_per_channel() {
        let s = (2.0 * std::f32::consts::PI * 1000.0 * i as f32 / 48_000.0).sin() * 0.5;
        pcm[i * 2] = s;
        pcm[i * 2 + 1] = s;
    }

    // Encode & decode 500 frames (= 10 seconds of continuous 48kHz stereo audio)
    let start = Instant::now();
    let mut total_bytes = 0usize;
    for _ in 0..500 {
        let pkt = enc.encode_f32(&pcm).unwrap();
        total_bytes += pkt.len();
        let out = dec.decode_f32(&pkt, false).unwrap();
        assert_eq!(out.len(), n_samples);
    }
    let elapsed = start.elapsed();
    let avg_kbps = (total_bytes as f64 * 8.0) / 10_000.0;
    println!(
        "10s continuous 48kHz stereo Opus encode+decode took {:?} ({:.1}x realtime), measured bitrate={:.1} kbps",
        elapsed,
        10.0 / elapsed.as_secs_f64(),
        avg_kbps
    );
    // Must easily beat 5x realtime on desktop CPU
    assert!(elapsed.as_secs_f64() < 2.0);
}

#[cfg(target_os = "linux")]
#[test]
fn real_pipewire_capture_and_virtual_mic_lifecycle() {
    let uid = std::env::var("UID").unwrap_or_else(|_| "1000".into());
    if !std::path::Path::new(&format!("/run/user/{uid}/pipewire-0")).exists() {
        return;
    }

    let devices = AudioDeviceManager::list_devices().expect("PipeWire list_devices failed");
    assert!(devices.available);
    println!(
        "PipeWire live nodes: {} outputs, {} inputs",
        devices.outputs.len(),
        devices.inputs.len()
    );

    let metrics = Arc::new(AudioMetrics::new());
    let cfg = AudioConfig::default();

    // 1. Start and cleanly stop real PipeWire System Audio capture
    let (mut cap, _rx) = AudioCapture::start(
        CaptureRequest {
            kind: CaptureSourceKind::SystemAudio,
            target_node_name: None,
            config: cfg.clone(),
        },
        Arc::clone(&metrics),
    )
    .expect("PipeWire system audio capture failed to initialize");
    std::thread::sleep(std::time::Duration::from_millis(120));
    cap.stop();

    // 2. Create real PipeWire Virtual Microphone ("WaveLink Virtual Microphone") and verify it appears in PipeWire graph!
    let mut virt_mic = PipeWireVirtualMic::start(cfg, Arc::clone(&metrics))
        .expect("PipeWire virtual microphone failed to initialize");
    std::thread::sleep(std::time::Duration::from_millis(200));

    let after = AudioDeviceManager::list_devices().expect("PipeWire list_devices after virtual mic failed");
    let found_virt = after
        .inputs
        .iter()
        .any(|d| d.name == "wavelink-virtual-mic" || d.is_wavelink_device);
    assert!(
        found_virt,
        "Expected 'wavelink-virtual-mic' Audio/Source node in live PipeWire graph! Found inputs: {:?}",
        after.inputs
    );
    virt_mic.stop();
}
