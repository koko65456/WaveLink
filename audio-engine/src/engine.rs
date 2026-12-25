//! Modular `AudioEngine` orchestrating capture, Opus encoding/decoding, adaptive jitter buffering,
//! PipeWire virtual microphone output, CPAL speaker playback, and real-time metrics.

use crate::buffering::{AdaptiveJitterBuffer, BufferedPacket, JitterPopResult};
use crate::capture::{AudioCapture, CaptureRequest, CaptureSourceKind};
use crate::decoding::AudioDecoder;
use crate::devices::{AudioDeviceManager, AudioDeviceSnapshot};
use crate::encoding::AudioEncoder;
use crate::error::Result;
use crate::metrics::{AudioMetrics, AudioMetricsSnapshot, EngineState};
use crate::playback::{AudioPlaybackSink, CpalAudioOutput, PipeWireVirtualMic};
use crate::processing::AudioGainParams;
use parking_lot::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tracing::{error, info, warn};
use wavelink_protocol::{AudioConfig, AudioStreamId, StreamMode};

/// Callback invoked whenever an encoded Opus audio frame is ready for encrypted UDP transmission.
pub type EncodedPacketCallback = Arc<dyn Fn(AudioStreamId, u64, Vec<u8>) + Send + Sync>;

/// Callback invoked whenever a captured PCM f32 audio frame is ready for direct LAN WebSocket streaming.
pub type PcmFrameCallback = Arc<dyn Fn(u32, u8, &[f32]) + Send + Sync>;

/// Active incoming receive pipeline (JitterBuffer -> Opus Decoder -> VirtualMic or Speaker Output).
struct ReceivePipeline {
    jitter: Arc<Mutex<AdaptiveJitterBuffer>>,
    stop_flag: Arc<AtomicBool>,
    gain: Arc<parking_lot::RwLock<AudioGainParams>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl ReceivePipeline {
    fn start(
        config: AudioConfig,
        mut sink: Box<dyn AudioPlaybackSink>,
        metrics: Arc<AudioMetrics>,
    ) -> Result<Self> {
        let jitter = Arc::new(Mutex::new(AdaptiveJitterBuffer::new(
            config.frame_duration_ms,
            config.preset,
            config.custom_buffer_ms,
        )));
        let jitter_play = Arc::clone(&jitter);
        let stop_flag = Arc::new(AtomicBool::new(false));
        let stop_clone = Arc::clone(&stop_flag);
        let gain = Arc::new(parking_lot::RwLock::new(AudioGainParams::default()));
        let gain_clone = Arc::clone(&gain);

        let mut decoder = AudioDecoder::new(config.clone())?;
        let frame_dur = Duration::from_millis(config.frame_duration_ms as u64);
        let silence = vec![0.0f32; config.pcm_frame_samples_per_channel() * config.channels as usize];

        let thread = std::thread::Builder::new()
            .name("wavelink-audio-playout".into())
            .spawn(move || {
                let mut next_tick = Instant::now();
                while !stop_clone.load(Ordering::Relaxed) {
                    next_tick += frame_dur;
                    let now = Instant::now();
                    if next_tick > now {
                        std::thread::sleep(next_tick - now);
                    } else if now.duration_since(next_tick) > frame_dur * 4 {
                        next_tick = now;
                    }

                    sink.set_gain(*gain_clone.read());

                    let (pop_res, jb_stats) = {
                        let mut jb = jitter_play.lock();
                        let res = jb.pop();
                        let st = jb.stats();
                        (res, st)
                    };

                    metrics.record_buffer_ms(jb_stats.current_target_ms);
                    metrics.record_jitter_us(jb_stats.jitter_us);

                    match pop_res {
                        JitterPopResult::Packet(opus) => match decoder.decode_f32(&opus, false) {
                            Ok(pcm) => sink.write_samples(&pcm),
                            Err(e) => warn!("Opus decode error: {e}"),
                        },
                        JitterPopResult::RecoverWithFec { next_packet } => {
                            metrics.add_packets_lost(1);
                            match decoder.decode_f32(&next_packet, true) {
                                Ok(pcm) => sink.write_samples(&pcm),
                                Err(_) => {
                                    if let Ok(plc) = decoder.decode_plc_f32() {
                                        metrics.inc_plc_frame();
                                        sink.write_samples(&plc);
                                    }
                                }
                            }
                        }
                        JitterPopResult::MissingPacketPlc => {
                            metrics.add_packets_lost(1);
                            metrics.inc_plc_frame();
                            if let Ok(plc) = decoder.decode_plc_f32() {
                                sink.write_samples(&plc);
                            }
                        }
                        JitterPopResult::BufferingUnderrun => {
                            sink.write_samples(&silence);
                        }
                    }
                }
                sink.stop();
            })
            .expect("failed to spawn audio playout thread");

        Ok(Self {
            jitter,
            stop_flag,
            gain,
            thread: Some(thread),
        })
    }

    fn push_packet(&self, pkt: BufferedPacket) -> bool {
        self.jitter.lock().push(pkt, Instant::now())
    }

    fn set_gain(&self, params: AudioGainParams) {
        *self.gain.write() = params;
    }

    fn stop(&mut self) {
        self.stop_flag.store(true, Ordering::SeqCst);
        if let Some(h) = self.thread.take() {
            let _ = h.join();
        }
    }
}

impl Drop for ReceivePipeline {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Active outgoing capture + Opus encoding pipeline.
struct SendPipeline {
    capture: AudioCapture,
    stop_flag: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
    encoder_bitrate_target: Arc<std::sync::atomic::AtomicU32>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl SendPipeline {
    fn start(
        req: CaptureRequest,
        stream_id: AudioStreamId,
        voice_optimized: bool,
        metrics: Arc<AudioMetrics>,
        on_encoded: EncodedPacketCallback,
    ) -> Result<Self> {
        let initial_bitrate = req.config.bitrate_bps;
        let frame_us = (req.config.frame_duration_ms as u64) * 1000;
        let mut encoder = AudioEncoder::new(req.config.clone(), voice_optimized)?;
        let (capture, frame_rx) = AudioCapture::start(req, Arc::clone(&metrics))?;

        let stop_flag = Arc::new(AtomicBool::new(false));
        let stop_clone = Arc::clone(&stop_flag);
        let paused = Arc::new(AtomicBool::new(false));
        let paused_clone = Arc::clone(&paused);
        let bitrate_target = Arc::new(std::sync::atomic::AtomicU32::new(initial_bitrate));
        let bitrate_clone = Arc::clone(&bitrate_target);

        let thread = std::thread::Builder::new()
            .name("wavelink-opus-encode".into())
            .spawn(move || {
                let mut current_br = initial_bitrate;
                let mut timestamp_us: u64 = 0;
                let mut window_bytes: u64 = 0;
                let mut window_start = Instant::now();

                while !stop_clone.load(Ordering::Relaxed) {
                    let frame = match frame_rx.recv_timeout(Duration::from_millis(100)) {
                        Ok(f) => f,
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
                        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                    };

                    if paused_clone.load(Ordering::Relaxed) {
                        continue;
                    }

                    let desired_br = bitrate_clone.load(Ordering::Relaxed);
                    if desired_br != current_br && encoder.set_bitrate(desired_br).is_ok() {
                        current_br = desired_br;
                    }

                    match encoder.encode_f32(&frame) {
                        Ok(opus_bytes) => {
                            window_bytes += opus_bytes.len() as u64;
                            let elapsed = window_start.elapsed();
                            if elapsed >= Duration::from_secs(1) {
                                let bps = ((window_bytes * 8) as f64 / elapsed.as_secs_f64()) as u32;
                                metrics.record_bitrate_bps(bps);
                                window_bytes = 0;
                                window_start = Instant::now();
                            }
                            metrics.inc_packets_sent();
                            on_encoded(stream_id, timestamp_us, opus_bytes);
                            timestamp_us = timestamp_us.wrapping_add(frame_us);
                        }
                        Err(e) => error!("Opus encode failure: {e}"),
                    }
                }
            })
            .expect("failed to spawn Opus encoder thread");

        Ok(Self {
            capture,
            stop_flag,
            paused,
            encoder_bitrate_target: bitrate_target,
            thread: Some(thread),
        })
    }

    fn set_gain(&self, params: AudioGainParams) {
        self.capture.set_gain(params);
    }

    fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::Relaxed);
    }

    fn set_bitrate(&self, bitrate_bps: u32) {
        self.encoder_bitrate_target
            .store(bitrate_bps, Ordering::Relaxed);
    }

    fn stop(&mut self) {
        self.stop_flag.store(true, Ordering::SeqCst);
        self.capture.stop();
        if let Some(h) = self.thread.take() {
            let _ = h.join();
        }
    }
}

impl Drop for SendPipeline {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Active outgoing capture pipeline broadcasting raw PCM f32 frames to direct QR Web receivers.
struct PcmBroadcastPipeline {
    capture: AudioCapture,
    stop_flag: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl PcmBroadcastPipeline {
    fn start(
        req: CaptureRequest,
        metrics: Arc<AudioMetrics>,
        on_pcm: PcmFrameCallback,
    ) -> Result<Self> {
        let sample_rate = req.config.sample_rate;
        let channels = req.config.channels;
        let (capture, frame_rx) = AudioCapture::start(req, Arc::clone(&metrics))?;

        let stop_flag = Arc::new(AtomicBool::new(false));
        let stop_clone = Arc::clone(&stop_flag);
        let paused = Arc::new(AtomicBool::new(false));
        let paused_clone = Arc::clone(&paused);

        let thread = std::thread::Builder::new()
            .name("wavelink-web-pcm-broadcast".into())
            .spawn(move || {
                let mut window_bytes: u64 = 0;
                let mut window_start = Instant::now();

                while !stop_clone.load(Ordering::Relaxed) {
                    let frame = match frame_rx.recv_timeout(Duration::from_millis(100)) {
                        Ok(f) => f,
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
                        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                    };

                    if paused_clone.load(Ordering::Relaxed) {
                        continue;
                    }

                    // 16-bit PCM wire size = 2 bytes per sample
                    window_bytes += (frame.len() * 2) as u64;
                    let elapsed = window_start.elapsed();
                    if elapsed >= Duration::from_secs(1) {
                        let bps = ((window_bytes * 8) as f64 / elapsed.as_secs_f64()) as u32;
                        metrics.record_bitrate_bps(bps);
                        window_bytes = 0;
                        window_start = Instant::now();
                    }

                    metrics.inc_packets_sent();
                    on_pcm(sample_rate, channels, &frame);
                }
            })
            .expect("failed to spawn web PCM broadcast thread");

        Ok(Self {
            capture,
            stop_flag,
            paused,
            thread: Some(thread),
        })
    }

    fn set_gain(&self, params: AudioGainParams) {
        self.capture.set_gain(params);
    }

    fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::Relaxed);
    }

    fn stop(&mut self) {
        self.stop_flag.store(true, Ordering::SeqCst);
        self.capture.stop();
        if let Some(h) = self.thread.take() {
            let _ = h.join();
        }
    }
}

impl Drop for PcmBroadcastPipeline {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Top-level Desktop AudioEngine managing all 5 WaveLink streaming modes plus direct QR Web streaming.
pub struct AudioEngine {
    metrics: Arc<AudioMetrics>,
    send_pipeline: Mutex<Option<SendPipeline>>,
    recv_pipeline: Mutex<Option<ReceivePipeline>>,
    pcm_pipeline: Mutex<Option<PcmBroadcastPipeline>>,
    active_mode: Mutex<Option<StreamMode>>,
    active_config: Mutex<AudioConfig>,
    send_gain: Mutex<AudioGainParams>,
    recv_gain: Mutex<AudioGainParams>,
}

impl AudioEngine {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            metrics: Arc::new(AudioMetrics::new()),
            send_pipeline: Mutex::new(None),
            recv_pipeline: Mutex::new(None),
            pcm_pipeline: Mutex::new(None),
            active_mode: Mutex::new(None),
            active_config: Mutex::new(AudioConfig::default()),
            send_gain: Mutex::new(AudioGainParams::default()),
            recv_gain: Mutex::new(AudioGainParams::default()),
        })
    }

    pub fn metrics(&self) -> Arc<AudioMetrics> {
        Arc::clone(&self.metrics)
    }

    pub fn metrics_snapshot(&self) -> AudioMetricsSnapshot {
        self.metrics.snapshot()
    }

    pub fn list_devices(&self) -> Result<AudioDeviceSnapshot> {
        AudioDeviceManager::list_devices()
    }

    /// Starts real audio streaming pipelines for the requested WaveLink `StreamMode`.
    pub fn start_stream(
        &self,
        mode: StreamMode,
        config: AudioConfig,
        capture_device_node: Option<String>,
        playback_device_name: Option<String>,
        on_encoded: EncodedPacketCallback,
    ) -> Result<()> {
        config.validate()?;
        self.stop_stream();
        self.metrics.reset_for_new_session();
        self.metrics.set_state(EngineState::Starting);

        let res = (|| -> Result<()> {
            match mode {
                StreamMode::DesktopToAndroid => {
                    let sp = SendPipeline::start(
                        CaptureRequest {
                            kind: CaptureSourceKind::SystemAudio,
                            target_node_name: capture_device_node,
                            config: config.clone(),
                            mute_desktop_speakers: false,
                        },
                        AudioStreamId::DesktopSystemToAndroid,
                        false,
                        Arc::clone(&self.metrics),
                        on_encoded,
                    )?;
                    sp.set_gain(*self.send_gain.lock());
                    *self.send_pipeline.lock() = Some(sp);
                }
                StreamMode::DesktopMicToAndroid => {
                    let sp = SendPipeline::start(
                        CaptureRequest {
                            kind: CaptureSourceKind::DesktopMicrophone,
                            target_node_name: capture_device_node,
                            config: config.clone(),
                            mute_desktop_speakers: false,
                        },
                        AudioStreamId::DesktopMicToAndroid,
                        true,
                        Arc::clone(&self.metrics),
                        on_encoded,
                    )?;
                    sp.set_gain(*self.send_gain.lock());
                    *self.send_pipeline.lock() = Some(sp);
                }
                StreamMode::AndroidMicToDesktop => {
                    let sink: Box<dyn AudioPlaybackSink> =
                        match PipeWireVirtualMic::start(config.clone(), Arc::clone(&self.metrics)) {
                            Ok(virt_mic) => Box::new(virt_mic),
                            Err(e) => {
                                warn!("PipeWire virtual mic unavailable ({e}); routing to selected CPAL virtual/output sink");
                                let out = CpalAudioOutput::start(
                                    config.clone(),
                                    playback_device_name.as_deref(),
                                    Arc::clone(&self.metrics),
                                )?;
                                Box::new(out)
                            }
                        };
                    let rp = ReceivePipeline::start(
                        config.clone(),
                        sink,
                        Arc::clone(&self.metrics),
                    )?;
                    rp.set_gain(*self.recv_gain.lock());
                    *self.recv_pipeline.lock() = Some(rp);
                }
                StreamMode::AndroidAudioToDesktop => {
                    let out = CpalAudioOutput::start(
                        config.clone(),
                        playback_device_name.as_deref(),
                        Arc::clone(&self.metrics),
                    )?;
                    let rp = ReceivePipeline::start(
                        config.clone(),
                        Box::new(out),
                        Arc::clone(&self.metrics),
                    )?;
                    rp.set_gain(*self.recv_gain.lock());
                    *self.recv_pipeline.lock() = Some(rp);
                }
                StreamMode::TwoWay => {
                    // Feedback prevention: Desktop captures system audio (or explicitly selected mic)
                    // while Android mic routes to WaveLink Virtual Microphone (never directly to speakers!).
                    let sp = SendPipeline::start(
                        CaptureRequest {
                            kind: CaptureSourceKind::SystemAudio,
                            target_node_name: capture_device_node,
                            config: config.clone(),
                            mute_desktop_speakers: false,
                        },
                        AudioStreamId::DesktopSystemToAndroid,
                        false,
                        Arc::clone(&self.metrics),
                        on_encoded,
                    )?;
                    sp.set_gain(*self.send_gain.lock());
                    let sink: Box<dyn AudioPlaybackSink> =
                        match PipeWireVirtualMic::start(config.clone(), Arc::clone(&self.metrics)) {
                            Ok(virt_mic) => Box::new(virt_mic),
                            Err(e) => {
                                warn!("PipeWire virtual mic unavailable ({e}); routing two-way reverse audio to CPAL device");
                                let out = CpalAudioOutput::start(
                                    config.clone(),
                                    playback_device_name.as_deref(),
                                    Arc::clone(&self.metrics),
                                )?;
                                Box::new(out)
                            }
                        };
                    let rp = ReceivePipeline::start(
                        config.clone(),
                        sink,
                        Arc::clone(&self.metrics),
                    )?;
                    rp.set_gain(*self.recv_gain.lock());
                    *self.send_pipeline.lock() = Some(sp);
                    *self.recv_pipeline.lock() = Some(rp);
                }
            }
            Ok(())
        })();

        match res {
            Ok(()) => {
                *self.active_mode.lock() = Some(mode);
                *self.active_config.lock() = config;
                self.metrics.set_state(EngineState::Streaming);
                info!("AudioEngine streaming active in mode {:?}", mode);
                Ok(())
            }
            Err(e) => {
                self.stop_stream();
                self.metrics.set_state(EngineState::Error);
                Err(e)
            }
        }
    }

    /// Feeds a decrypted incoming UDP audio packet into the active receive jitter buffer.
    pub fn push_incoming_audio(&self, pkt: BufferedPacket) {
        self.metrics.inc_packets_received();
        let guard = self.recv_pipeline.lock();
        if let Some(rp) = guard.as_ref() {
            if !rp.push_packet(pkt) {
                self.metrics.inc_late_dropped();
            }
        }
    }

    /// Starts direct real-time PCM capture for zero-app QR Web browser listeners (Android & iPhone).
    /// When `mute_desktop_speakers` is `true` with `SystemAudio` on Linux PipeWire, routes system
    /// audio exclusively through `WaveLink Virtual Speaker` so laptop speakers stay completely silent.
    pub fn start_pcm_broadcast(
        &self,
        kind: CaptureSourceKind,
        config: AudioConfig,
        capture_device_node: Option<String>,
        mute_desktop_speakers: bool,
        on_pcm: PcmFrameCallback,
    ) -> Result<()> {
        config.validate()?;
        self.stop_pcm_broadcast();
        let native_active = self.active_mode.lock().is_some();
        if !native_active {
            self.metrics.reset_for_new_session();
            self.metrics.set_state(EngineState::Starting);
        }

        let pp = PcmBroadcastPipeline::start(
            CaptureRequest {
                kind,
                target_node_name: capture_device_node,
                config: config.clone(),
                mute_desktop_speakers,
            },
            Arc::clone(&self.metrics),
            on_pcm,
        );

        match pp {
            Ok(pipeline) => {
                pipeline.set_gain(*self.send_gain.lock());
                *self.pcm_pipeline.lock() = Some(pipeline);
                *self.active_config.lock() = config;
                self.metrics.set_state(EngineState::Streaming);
                info!("AudioEngine QR Web PCM broadcast started ({kind:?})");
                Ok(())
            }
            Err(e) => {
                if !native_active {
                    self.metrics.set_state(EngineState::Error);
                }
                Err(e)
            }
        }
    }

    pub fn is_pcm_broadcasting(&self) -> bool {
        self.pcm_pipeline.lock().is_some()
    }

    pub fn stop_pcm_broadcast(&self) {
        if let Some(mut pp) = self.pcm_pipeline.lock().take() {
            pp.stop();
        }
        if self.active_mode.lock().is_none() {
            self.metrics.set_state(EngineState::Idle);
        }
    }

    pub fn set_send_gain(&self, params: AudioGainParams) {
        *self.send_gain.lock() = params;
        if let Some(sp) = self.send_pipeline.lock().as_ref() {
            sp.set_gain(params);
        }
        if let Some(pp) = self.pcm_pipeline.lock().as_ref() {
            pp.set_gain(params);
        }
    }

    pub fn set_recv_gain(&self, params: AudioGainParams) {
        *self.recv_gain.lock() = params;
        if let Some(rp) = self.recv_pipeline.lock().as_ref() {
            rp.set_gain(params);
        }
    }

    pub fn set_paused(&self, paused: bool) {
        let mut any = false;
        if let Some(sp) = self.send_pipeline.lock().as_ref() {
            sp.set_paused(paused);
            any = true;
        }
        if let Some(pp) = self.pcm_pipeline.lock().as_ref() {
            pp.set_paused(paused);
            any = true;
        }
        if any {
            self.metrics.set_state(if paused {
                EngineState::Paused
            } else {
                EngineState::Streaming
            });
        }
    }

    pub fn set_bitrate(&self, bitrate_bps: u32) {
        self.active_config.lock().bitrate_bps = bitrate_bps;
        if let Some(sp) = self.send_pipeline.lock().as_ref() {
            sp.set_bitrate(bitrate_bps);
        }
    }

    pub fn active_mode(&self) -> Option<StreamMode> {
        *self.active_mode.lock()
    }

    pub fn stop_stream(&self) {
        if let Some(mut sp) = self.send_pipeline.lock().take() {
            sp.stop();
        }
        if let Some(mut rp) = self.recv_pipeline.lock().take() {
            rp.stop();
        }
        *self.active_mode.lock() = None;
        if self.pcm_pipeline.lock().is_none() {
            self.metrics.set_state(EngineState::Idle);
        }
    }
}
