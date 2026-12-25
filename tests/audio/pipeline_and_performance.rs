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

    let original_default = devices.default_output_id.clone();

    // 1. Start and cleanly stop real PipeWire System Audio capture (monitor mode)
    let (mut cap, _rx) = AudioCapture::start(
        CaptureRequest {
            kind: CaptureSourceKind::SystemAudio,
            target_node_name: None,
            config: cfg.clone(),
            mute_desktop_speakers: false,
        },
        Arc::clone(&metrics),
    )
    .expect("PipeWire system audio capture failed to initialize");
    std::thread::sleep(std::time::Duration::from_millis(120));
    cap.stop();

    // 1b. Verify Phone-Only Virtual Speaker (`wavelink-virtual-speaker`) creates an Audio/Sink,
    //     switches PipeWire default output to it (muting laptop speakers), and restores the original sink on stop!
    let (mut virt_cap, _vrx) = AudioCapture::start(
        CaptureRequest {
            kind: CaptureSourceKind::SystemAudio,
            target_node_name: None,
            config: cfg.clone(),
            mute_desktop_speakers: true,
        },
        Arc::clone(&metrics),
    )
    .expect("PipeWire WaveLink Virtual Speaker failed to initialize");
    std::thread::sleep(std::time::Duration::from_millis(260));

    let during_virt = AudioDeviceManager::list_devices().expect("PipeWire list_devices during virtual speaker");
    let found_virt_sink = during_virt
        .outputs
        .iter()
        .any(|d| d.name == "wavelink-virtual-speaker");
    assert!(
        found_virt_sink,
        "Expected 'wavelink-virtual-speaker' Audio/Sink in PipeWire graph! Found outputs: {:?}",
        during_virt.outputs
    );
    assert_eq!(
        during_virt.default_output_id.as_deref(),
        Some("wavelink-virtual-speaker"),
        "Expected PipeWire default output sink to switch to wavelink-virtual-speaker"
    );

    // Feed real 0.3s 440Hz tone into wavelink-virtual-speaker via pw-play if installed,
    // verifying non-zero audio arrives cleanly at real-time pace without leaking to laptop speakers!
    if std::path::Path::new("/tmp/wl_test_tone.wav").exists() {
        let mut child = std::process::Command::new("pw-play")
            .args(["--target", "wavelink-virtual-speaker", "/tmp/wl_test_tone.wav"])
            .spawn()
            .expect("spawn pw-play");
        let start_t = Instant::now();
        let mut recv_frames = 0usize;
        let mut max_abs = 0.0f32;
        while start_t.elapsed() < std::time::Duration::from_millis(650) {
            if let Ok(frame) = _vrx.recv_timeout(std::time::Duration::from_millis(50)) {
                recv_frames += 1;
                for &s in &frame {
                    if s.abs() > max_abs {
                        max_abs = s.abs();
                    }
                }
            }
        }
        let _ = child.wait();
        println!(
            "WaveLink Virtual Speaker live capture: received {} frames in {:?}, peak={:.3}",
            recv_frames,
            start_t.elapsed(),
            max_abs
        );
        assert!(recv_frames >= 10, "Expected >=10 frames from Virtual Speaker, got {recv_frames}");
        assert!(max_abs > 0.1, "Expected non-zero tone audio in Virtual Speaker, peak={max_abs}");
    }

    virt_cap.stop();
    std::thread::sleep(std::time::Duration::from_millis(160));
    let restored = AudioDeviceManager::list_devices().expect("PipeWire list_devices after restore");
    if let Some(ref orig) = original_default {
        if orig != "wavelink-virtual-speaker" {
            assert_eq!(
                restored.default_output_id.as_deref(),
                Some(orig.as_str()),
                "Expected PipeWire default sink to restore to '{orig}'"
            );
        }
    }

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
