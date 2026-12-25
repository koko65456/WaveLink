//! Cross-platform real audio capture:
//! - Linux: Native PipeWire capture (`STREAM_CAPTURE_SINK` for system audio & `Audio/Source` for mic),
//!   with automatic CPAL input fallback when PipeWire is unavailable.
//! - Windows: Native WASAPI Loopback capture (built into CPAL when building an input stream on a Render device!)
//!   for system audio, and native WASAPI mic capture.
//! - macOS: Native CoreAudio capture via CPAL (microphones and virtual loopback devices such as BlackHole).

use crate::error::{AudioError, Result};
use crate::metrics::AudioMetrics;
use crate::processing::{
    convert_channels_f32, process_pcm_f32, resample_interleaved_f32, AudioGainParams,
};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use parking_lot::RwLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
#[cfg(target_os = "linux")]
use std::sync::mpsc::SyncSender;
use std::sync::Arc;
use std::thread::JoinHandle;
use tracing::{error, info, warn};
use wavelink_protocol::AudioConfig;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureSourceKind {
    /// Captures system playback audio (PipeWire sink monitor / Windows WASAPI Loopback / macOS loopback).
    SystemAudio,
    /// Captures a desktop microphone.
    DesktopMicrophone,
}

#[derive(Debug, Clone)]
pub struct CaptureRequest {
    pub kind: CaptureSourceKind,
    /// Optional device name; `None` follows the default system device.
    pub target_node_name: Option<String>,
    pub config: AudioConfig,
    /// When `true` with `SystemAudio` on Linux PipeWire, creates a native `WaveLink Virtual Speaker`
    /// (`Audio/Sink`) and routes system audio exclusively into it so laptop speakers stay silent
    /// while streaming — automatically restoring the original speaker sink on stop/drop.
    pub mute_desktop_speakers: bool,
}

/// Live capture handle yielding exact interleaved PCM f32 frames (`pcm_frame_samples_per_channel * channels`).
pub struct AudioCapture {
    stop_flag: Arc<AtomicBool>,
    gain: Arc<RwLock<AudioGainParams>>,
    #[cfg(target_os = "linux")]
    quit_tx: Option<pipewire::channel::Sender<()>>,
    thread: Option<JoinHandle<()>>,
    cpal_stream: Option<cpal::Stream>,
}

// Safety: `cpal::Stream` is owned exclusively by `AudioCapture` for Drop cleanup.
unsafe impl Send for AudioCapture {}

impl AudioCapture {
    pub fn set_gain(&self, params: AudioGainParams) {
        *self.gain.write() = params;
    }

    pub fn stop(&mut self) {
        self.stop_flag.store(true, Ordering::SeqCst);
        self.cpal_stream = None;
        #[cfg(target_os = "linux")]
        if let Some(tx) = self.quit_tx.take() {
            let _ = tx.send(());
        }
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }

    /// Starts real OS-native audio capture and returns `(AudioCapture, Receiver<Vec<f32>>)`.
    pub fn start(
        req: CaptureRequest,
        metrics: Arc<AudioMetrics>,
    ) -> Result<(Self, Receiver<Vec<f32>>)> {
        req.config.validate()?;

        #[cfg(target_os = "linux")]
        {
            match start_pipewire_capture(req.clone(), Arc::clone(&metrics)) {
                Ok(pair) => return Ok(pair),
                Err(pw_err) => {
                    warn!("PipeWire capture failed ({pw_err}); attempting CPAL capture fallback");
                    return start_cpal_capture(req, metrics);
                }
            }
        }

        #[cfg(not(target_os = "linux"))]
        {
            start_cpal_capture(req, metrics)
        }
    }
}

impl Drop for AudioCapture {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Starts real CPAL audio capture:
/// - On Windows + `SystemAudio`: opens the Render output device with `build_input_stream` which triggers
///   native `AUDCLNT_STREAMFLAGS_LOOPBACK` in CPAL's WASAPI host!
/// - On macOS + `SystemAudio`: opens the user-selected device or auto-detected virtual loopback (`BlackHole` / `Loopback` / `Soundflower`).
/// - On any OS + `DesktopMicrophone`: opens the selected or default input microphone device.
fn start_cpal_capture(
    req: CaptureRequest,
    metrics: Arc<AudioMetrics>,
) -> Result<(AudioCapture, Receiver<Vec<f32>>)> {
    let host = cpal::default_host();

    let (device, hw_config) = match req.kind {
        CaptureSourceKind::SystemAudio => {
            #[cfg(target_os = "windows")]
            {
                let dev = if let Some(ref target) = req.target_node_name {
                    host.output_devices()
                        .ok()
                        .and_then(|mut ds| {
                            ds.find(|d| d.name().map(|n| n.contains(target)).unwrap_or(false))
                        })
                        .or_else(|| host.default_output_device())
                } else {
                    host.default_output_device()
                }
                .ok_or_else(|| {
                    AudioError::DeviceUnavailable("No Windows audio output device available for WASAPI loopback capture".into())
                })?;
                let cfg = dev.default_output_config().map_err(|e| {
                    AudioError::DeviceUnavailable(format!("WASAPI loopback config query failed: {e}"))
                })?;
                (dev, cfg)
            }
            #[cfg(target_os = "macos")]
            {
                let dev = if let Some(ref target) = req.target_node_name {
                    host.input_devices()
                        .ok()
                        .and_then(|mut ds| {
                            ds.find(|d| d.name().map(|n| n.contains(target)).unwrap_or(false))
                        })
                } else {
                    host.input_devices().ok().and_then(|mut ds| {
                        ds.find(|d| {
                            d.name()
                                .map(|n| {
                                    let l = n.to_ascii_lowercase();
                                    l.contains("blackhole")
                                        || l.contains("loopback")
                                        || l.contains("soundflower")
                                })
                                .unwrap_or(false)
                        })
                    })
                }
                .ok_or_else(|| {
                    AudioError::DeviceUnavailable(
                        "macOS system audio capture requires selecting a CoreAudio loopback device (such as BlackHole 2ch) in Audio Devices."
                            .into(),
                    )
                })?;
                let cfg = dev.default_input_config().map_err(|e| {
                    AudioError::DeviceUnavailable(format!("CoreAudio input config failed: {e}"))
                })?;
                (dev, cfg)
            }
            #[cfg(not(any(target_os = "windows", target_os = "macos")))]
            {
                let dev = host.default_input_device().ok_or_else(|| {
                    AudioError::DeviceUnavailable(
                        "PipeWire is not running and no fallback ALSA/PulseAudio capture device was found."
                            .into(),
                    )
                })?;
                let cfg = dev.default_input_config().map_err(|e| {
                    AudioError::DeviceUnavailable(format!("CPAL input config failed: {e}"))
                })?;
                (dev, cfg)
            }
        }
        CaptureSourceKind::DesktopMicrophone => {
            let dev = if let Some(ref target) = req.target_node_name {
                host.input_devices()
                    .ok()
                    .and_then(|mut ds| {
                        ds.find(|d| d.name().map(|n| n.contains(target)).unwrap_or(false))
                    })
                    .or_else(|| host.default_input_device())
            } else {
                host.default_input_device()
            }
            .ok_or_else(|| AudioError::DeviceUnavailable("No microphone input device available".into()))?;
            let cfg = dev.default_input_config().map_err(|e| {
                AudioError::DeviceUnavailable(format!("Microphone config query failed: {e}"))
            })?;
            (dev, cfg)
        }
    };

    let hw_rate = hw_config.sample_rate().0;
    let hw_channels = hw_config.channels() as u8;
    let target_rate = req.config.sample_rate;
    let target_channels = req.config.channels;
    let target_frame_frames = req.config.pcm_frame_samples_per_channel();
    let hw_frame_frames = ((hw_rate as usize) * (req.config.frame_duration_ms as usize)) / 1000;
    let hw_frame_samples = hw_frame_frames * hw_channels as usize;

    let (frame_tx, frame_rx) = mpsc::sync_channel::<Vec<f32>>(32);
    let stop_flag = Arc::new(AtomicBool::new(false));
    let gain = Arc::new(RwLock::new(AudioGainParams::default()));

    let stop_cb = Arc::clone(&stop_flag);
    let gain_cb = Arc::clone(&gain);
    let metrics_cb = Arc::clone(&metrics);
    let accum = Arc::new(parking_lot::Mutex::new(Vec::<f32>::with_capacity(
        hw_frame_samples * 2,
    )));
    let accum_cb = Arc::clone(&accum);

    let process_f32_chunk = move |samples: &[f32]| {
        if stop_cb.load(Ordering::Relaxed) {
            return;
        }
        let mut buf = accum_cb.lock();
        buf.extend_from_slice(samples);
        while buf.len() >= hw_frame_samples {
            let raw_chunk: Vec<f32> = buf.drain(..hw_frame_samples).collect();
            let ch_matched = convert_channels_f32(&raw_chunk, hw_channels, target_channels);
            let mut final_frame = if hw_rate != target_rate {
                resample_interleaved_f32(
                    &ch_matched,
                    target_channels as usize,
                    hw_rate,
                    target_rate,
                    target_frame_frames,
                )
            } else {
                ch_matched
            };
            let params = *gain_cb.read();
            let (rms, clipped) = process_pcm_f32(&mut final_frame, params);
            metrics_cb.set_input_rms(rms);
            if clipped {
                metrics_cb.inc_clipping();
            }
            if frame_tx.try_send(final_frame).is_err() {
                warn!("Capture backpressure: dropped one PCM frame");
            }
        }
    };

    let err_fn = |err| error!("CPAL capture stream error: {err}");
    let stream_cfg: cpal::StreamConfig = hw_config.clone().into();

    let stream = match hw_config.sample_format() {
        cpal::SampleFormat::F32 => device.build_input_stream(
            &stream_cfg,
            move |data: &[f32], _| process_f32_chunk(data),
            err_fn,
            None,
        ),
        cpal::SampleFormat::I16 => device.build_input_stream(
            &stream_cfg,
            move |data: &[i16], _| {
                let f32s: Vec<f32> = data.iter().map(|&s| s as f32 / 32768.0).collect();
                process_f32_chunk(&f32s);
            },
            err_fn,
            None,
        ),
        cpal::SampleFormat::U16 => device.build_input_stream(
            &stream_cfg,
            move |data: &[u16], _| {
                let f32s: Vec<f32> = data
                    .iter()
                    .map(|&s| (s as f32 - 32768.0) / 32768.0)
                    .collect();
                process_f32_chunk(&f32s);
            },
            err_fn,
            None,
        ),
        other => {
            return Err(AudioError::DeviceUnavailable(format!(
                "Unsupported capture sample format: {other:?}"
            )))
        }
    }
    .map_err(|e| AudioError::DeviceUnavailable(format!("CPAL build_input_stream failed: {e}")))?;

    stream
        .play()
        .map_err(|e| AudioError::StreamInterrupted(format!("CPAL capture play failed: {e}")))?;

    info!(
        "CPAL native capture active ({:?}, hw={}Hz/{}ch -> target={}Hz/{}ch)",
        req.kind, hw_rate, hw_channels, target_rate, target_channels
    );

    Ok((
        AudioCapture {
            stop_flag,
            gain,
            #[cfg(target_os = "linux")]
            quit_tx: None,
            thread: None,
            cpal_stream: Some(stream),
        },
        frame_rx,
    ))
}

#[cfg(target_os = "linux")]
fn start_pipewire_capture(
    req: CaptureRequest,
    metrics: Arc<AudioMetrics>,
) -> Result<(AudioCapture, Receiver<Vec<f32>>)> {
    let (frame_tx, frame_rx) = mpsc::sync_channel::<Vec<f32>>(32);
    let (ready_tx, ready_rx) = mpsc::channel::<Result<()>>();
    let (quit_tx, quit_rx) = pipewire::channel::channel::<()>();

    let stop_flag = Arc::new(AtomicBool::new(false));
    let stop_clone = Arc::clone(&stop_flag);
    let gain = Arc::new(RwLock::new(AudioGainParams::default()));
    let gain_clone = Arc::clone(&gain);

    let thread = std::thread::Builder::new()
        .name("wavelink-pw-capture".into())
        .spawn(move || {
            if let Err(e) = run_pipewire_capture_loop(
                req,
                frame_tx,
                metrics,
                gain_clone,
                stop_clone,
                quit_rx,
                ready_tx,
            ) {
                error!("PipeWire capture loop terminated with error: {e}");
            }
        })
        .map_err(|e| AudioError::PipeWire(format!("failed to spawn capture thread: {e}")))?;

    match ready_rx.recv_timeout(std::time::Duration::from_secs(5)) {
        Ok(Ok(())) => Ok((
            AudioCapture {
                stop_flag,
                gain,
                quit_tx: Some(quit_tx),
                thread: Some(thread),
                cpal_stream: None,
            },
            frame_rx,
        )),
        Ok(Err(e)) => {
            let _ = thread.join();
            Err(e)
        }
        Err(_) => {
            stop_flag.store(true, Ordering::SeqCst);
            let _ = quit_tx.send(());
            let _ = thread.join();
            Err(AudioError::PipeWire(
                "timed out waiting for PipeWire capture stream initialization".into(),
            ))
        }
    }
}

#[cfg(target_os = "linux")]
fn run_pipewire_capture_loop(
    req: CaptureRequest,
    frame_tx: SyncSender<Vec<f32>>,
    metrics: Arc<AudioMetrics>,
    gain: Arc<RwLock<AudioGainParams>>,
    stop_flag: Arc<AtomicBool>,
    quit_rx: pipewire::channel::Receiver<()>,
    ready_tx: mpsc::Sender<Result<()>>,
) -> Result<()> {
    use pipewire as pw;
    use pw::context::ContextRc;
    use pw::keys;
    use pw::main_loop::MainLoopRc;
    use pw::properties::properties;
    use pw::spa::param::audio::{AudioFormat, AudioInfoRaw};
    use pw::spa::param::ParamType;
    use pw::spa::pod::serialize::PodSerializer;
    use pw::spa::pod::{Object, Pod, Value};
    use pw::spa::utils::{Direction, SpaTypes};
    use pw::stream::{StreamBox, StreamFlags};
    use std::io::Cursor;

    pw::init();

    let mainloop = match MainLoopRc::new(None) {
        Ok(ml) => ml,
        Err(e) => {
            let err = AudioError::PipeWire(format!("PipeWire MainLoop failed: {e}"));
            let _ = ready_tx.send(Err(AudioError::PipeWire(err.to_string())));
            return Err(err);
        }
    };

    let context = match ContextRc::new(&mainloop, None) {
        Ok(c) => c,
        Err(e) => {
            let err = AudioError::PipeWire(format!("PipeWire Context failed: {e}"));
            let _ = ready_tx.send(Err(AudioError::PipeWire(err.to_string())));
            return Err(err);
        }
    };

    let core = match context.connect_rc(None) {
        Ok(c) => c,
        Err(e) => {
            let err = AudioError::PipeWire(format!("PipeWire connect failed: {e}"));
            let _ = ready_tx.send(Err(AudioError::PipeWire(err.to_string())));
            return Err(err);
        }
    };

    let ml_quit = mainloop.clone();
    let _quit_attach = quit_rx.attach(mainloop.loop_(), move |_| {
        ml_quit.quit();
    });

    let stream_name = match req.kind {
        CaptureSourceKind::SystemAudio if req.mute_desktop_speakers => {
            "WaveLink Virtual Speaker (Phone Only)"
        }
        CaptureSourceKind::SystemAudio => "WaveLink System Audio Capture",
        CaptureSourceKind::DesktopMicrophone => "WaveLink Microphone Capture",
    };

    let use_virtual_speaker =
        req.kind == CaptureSourceKind::SystemAudio && req.mute_desktop_speakers;

    // Save the user's original output sink BEFORE switching to WaveLink Virtual Speaker
    let saved_default_sink = if use_virtual_speaker {
        crate::devices::pick_restore_sink_name()
    } else {
        None
    };

    let pos_str = if req.config.channels == 1 {
        "MONO"
    } else {
        "FL,FR"
    };

    let mut props = if use_virtual_speaker {
        properties! {
            *keys::MEDIA_TYPE => "Audio",
            *keys::MEDIA_CATEGORY => "Playback",
            *keys::MEDIA_CLASS => "Audio/Sink",
            *keys::NODE_VIRTUAL => "true",
            *keys::NODE_NAME => "wavelink-virtual-speaker",
            *keys::NODE_DESCRIPTION => "WaveLink Virtual Speaker",
            *keys::APP_NAME => "WaveLink",
            "audio.position" => pos_str,
            *keys::NODE_LATENCY => format!("{}/{}", req.config.pcm_frame_samples_per_channel(), req.config.sample_rate),
        }
    } else {
        properties! {
            *keys::MEDIA_TYPE => "Audio",
            *keys::MEDIA_CATEGORY => "Capture",
            *keys::MEDIA_ROLE => "Music",
            *keys::APP_NAME => "WaveLink",
            *keys::NODE_NAME => match req.kind {
                CaptureSourceKind::SystemAudio => "wavelink-system-capture",
                CaptureSourceKind::DesktopMicrophone => "wavelink-mic-capture",
            },
            *keys::NODE_LATENCY => format!("{}/{}", req.config.pcm_frame_samples_per_channel(), req.config.sample_rate),
        }
    };

    if req.kind == CaptureSourceKind::SystemAudio && !use_virtual_speaker {
        props.insert(*keys::STREAM_CAPTURE_SINK, "true");
    }
    if !use_virtual_speaker {
        if let Some(ref target) = req.target_node_name {
            if !target.trim().is_empty() {
                props.insert(*keys::TARGET_OBJECT, target.as_str());
            }
        }
    }

    let stream = match StreamBox::new(&core, stream_name, props) {
        Ok(s) => s,
        Err(e) => {
            let err = AudioError::PipeWire(format!("PipeWire StreamBox::new failed: {e}"));
            let _ = ready_tx.send(Err(AudioError::PipeWire(err.to_string())));
            return Err(err);
        }
    };

    let channels = req.config.channels as usize;
    let frame_floats = req.config.pcm_frame_samples_per_channel() * channels;
    let accum: Vec<f32> = Vec::with_capacity(frame_floats * 2);

    let _listener = stream
        .add_local_listener_with_user_data(accum)
        .state_changed(|_, _, old, new| {
            info!("PipeWire capture stream state: {:?} -> {:?}", old, new);
        })
        .process(move |stream, accum| {
            if stop_flag.load(Ordering::Relaxed) {
                return;
            }
            let Some(mut buffer) = stream.dequeue_buffer() else {
                return;
            };
            let datas = buffer.datas_mut();
            if datas.is_empty() {
                return;
            }
            let data = &mut datas[0];
            let n_bytes = data.chunk().size() as usize;
            let offset = data.chunk().offset() as usize;
            let Some(slice) = data.data() else {
                return;
            };
            if offset + n_bytes > slice.len() {
                return;
            }
            let bytes = &slice[offset..offset + n_bytes];
            let n_samples = bytes.len() / 4;
            for chunk in bytes[..n_samples * 4].chunks_exact(4) {
                accum.push(f32::from_ne_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
            }

            while accum.len() >= frame_floats {
                let mut frame: Vec<f32> = accum.drain(..frame_floats).collect();
                let params = *gain.read();
                let (rms, clipped) = process_pcm_f32(&mut frame, params);
                metrics.set_input_rms(rms);
                if clipped {
                    metrics.inc_clipping();
                }
                if frame_tx.try_send(frame).is_err() {
                    warn!("Capture ring backpressure: dropped one PCM frame");
                }
            }
        })
        .register()
        .map_err(|e| AudioError::PipeWire(format!("Stream listener register failed: {e}")))?;

    let mut audio_info = AudioInfoRaw::new();
    audio_info.set_format(AudioFormat::F32LE);
    audio_info.set_rate(req.config.sample_rate);
    audio_info.set_channels(req.config.channels as u32);

    let obj = Object {
        type_: SpaTypes::ObjectParamFormat.as_raw(),
        id: ParamType::EnumFormat.as_raw(),
        properties: audio_info.into(),
    };
    let pod_bytes: Vec<u8> = PodSerializer::serialize(Cursor::new(Vec::new()), &Value::Object(obj))
        .map_err(|e| AudioError::PipeWire(format!("SPA Pod serialization failed: {e:?}")))?
        .0
        .into_inner();
    let mut params = [Pod::from_bytes(&pod_bytes)
        .ok_or_else(|| AudioError::PipeWire("failed to build SPA Pod".into()))?];

    let connect_flags = if use_virtual_speaker {
        StreamFlags::MAP_BUFFERS | StreamFlags::RT_PROCESS
    } else {
        StreamFlags::AUTOCONNECT | StreamFlags::MAP_BUFFERS | StreamFlags::RT_PROCESS
    };

    if let Err(e) = stream.connect(Direction::Input, None, connect_flags, &mut params) {
        let err = AudioError::PipeWire(format!("PipeWire stream.connect failed: {e}"));
        let _ = ready_tx.send(Err(AudioError::PipeWire(err.to_string())));
        return Err(err);
    }

    // Activate Phone-Only routing: switch PipeWire default sink to `wavelink-virtual-speaker`
    // in a short helper once PipeWire has registered the new Audio/Sink node.
    if use_virtual_speaker {
        std::thread::spawn(|| {
            std::thread::sleep(std::time::Duration::from_millis(80));
            if let Err(e) = crate::devices::set_pipewire_default_sink("wavelink-virtual-speaker") {
                warn!("Could not switch PipeWire default sink to WaveLink Virtual Speaker: {e}");
            } else {
                info!("Switched system audio output to WaveLink Virtual Speaker (laptop speakers silent)");
            }
        });
    }

    let _ = ready_tx.send(Ok(()));
    info!(
        "PipeWire native capture active ({:?}, virtual_speaker={}, {} Hz, {} ch)",
        req.kind, use_virtual_speaker, req.config.sample_rate, req.config.channels
    );
    mainloop.run();

    // Always restore original laptop speakers when Phone-Only streaming stops!
    if let Some(ref prev) = saved_default_sink {
        if let Err(e) = crate::devices::set_pipewire_default_sink(prev) {
            warn!("Failed to restore previous PipeWire default sink '{prev}': {e}");
        } else {
            info!("Restored PipeWire default audio output to '{prev}'");
        }
    }
    Ok(())
}
