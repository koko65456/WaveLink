//! Real audio playback sinks:
//! 1. `PipeWireVirtualMic`: Native PipeWire `Audio/Source` node ("WaveLink Virtual Microphone")
//!    so Linux apps (Discord, OBS, Browser, etc.) can select the Android phone as a live microphone (Mode B).
//! 2. `CpalAudioOutput`: Cross-platform CPAL speaker/headphone output sink for Mode C (Android audio -> Desktop).

use crate::error::{AudioError, Result};
use crate::metrics::AudioMetrics;
use crate::processing::{process_pcm_f32, AudioGainParams};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use parking_lot::RwLock;
use ringbuf::traits::{Consumer, Producer, Split};
use ringbuf::HeapRb;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use tracing::{error, info};
use wavelink_protocol::AudioConfig;

/// Trait abstracting desktop audio output / virtual source backends (PipeWire, CPAL, future WASAPI).
pub trait AudioPlaybackSink: Send {
    /// Pushes interleaved PCM f32 samples into the real-time lock-free audio ring buffer.
    fn write_samples(&mut self, pcm_f32: &[f32]);
    fn set_gain(&self, params: AudioGainParams);
    fn stop(&mut self);
}

/// Native Linux PipeWire virtual microphone (`Audio/Source` node visible to all desktop applications).
pub struct PipeWireVirtualMic {
    producer: ringbuf::HeapProd<f32>,
    gain: Arc<RwLock<AudioGainParams>>,
    stop_flag: Arc<AtomicBool>,
    #[cfg(target_os = "linux")]
    quit_tx: Option<pipewire::channel::Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl PipeWireVirtualMic {
    #[cfg(target_os = "linux")]
    pub fn start(config: AudioConfig, metrics: Arc<AudioMetrics>) -> Result<Self> {
        config.validate()?;
        let ring_capacity = (config.sample_rate as usize) * (config.channels as usize) / 2; // 500ms lock-free ring
        let rb = HeapRb::<f32>::new(ring_capacity.max(4096));
        let (producer, consumer) = rb.split();

        let (ready_tx, ready_rx) = std::sync::mpsc::channel::<Result<()>>();
        let (quit_tx, quit_rx) = pipewire::channel::channel::<()>();
        let stop_flag = Arc::new(AtomicBool::new(false));
        let stop_clone = Arc::clone(&stop_flag);
        let gain = Arc::new(RwLock::new(AudioGainParams::default()));
        let gain_clone = Arc::clone(&gain);

        let thread = std::thread::Builder::new()
            .name("wavelink-pw-virtmic".into())
            .spawn(move || {
                if let Err(e) = run_virtual_mic_loop(
                    config, consumer, metrics, gain_clone, stop_clone, quit_rx, ready_tx,
                ) {
                    error!("PipeWire virtual mic loop exited with error: {e}");
                }
            })
            .map_err(|e| AudioError::PipeWire(format!("spawn virtual mic thread failed: {e}")))?;

        match ready_rx.recv_timeout(std::time::Duration::from_secs(5)) {
            Ok(Ok(())) => Ok(Self {
                producer,
                gain,
                stop_flag,
                quit_tx: Some(quit_tx),
                thread: Some(thread),
            }),
            Ok(Err(e)) => {
                let _ = thread.join();
                Err(e)
            }
            Err(_) => {
                stop_flag.store(true, Ordering::SeqCst);
                let _ = quit_tx.send(());
                let _ = thread.join();
                Err(AudioError::PipeWire(
                    "timed out initializing PipeWire Virtual Microphone".into(),
                ))
            }
        }
    }

    #[cfg(not(target_os = "linux"))]
    pub fn start(config: AudioConfig, metrics: Arc<AudioMetrics>) -> Result<Self> {
        // On Windows & macOS, Mode B routes decoded Android microphone audio through a virtual audio cable
        // (e.g. VB-Cable on Windows or BlackHole on macOS) via CpalAudioOutput.
        let _ = (config, metrics);
        Err(AudioError::DeviceUnavailable(
            "Native virtual microphone auto-creation is built into Linux PipeWire. On Windows/macOS, select VB-Cable or BlackHole as the Playback Output device."
                .into(),
        ))
    }
}

impl AudioPlaybackSink for PipeWireVirtualMic {
    fn write_samples(&mut self, pcm_f32: &[f32]) {
        let _ = self.producer.push_slice(pcm_f32);
    }

    fn set_gain(&self, params: AudioGainParams) {
        *self.gain.write() = params;
    }

    fn stop(&mut self) {
        self.stop_flag.store(true, Ordering::SeqCst);
        #[cfg(target_os = "linux")]
        if let Some(tx) = self.quit_tx.take() {
            let _ = tx.send(());
        }
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for PipeWireVirtualMic {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(target_os = "linux")]
fn run_virtual_mic_loop(
    config: AudioConfig,
    consumer: ringbuf::HeapCons<f32>,
    metrics: Arc<AudioMetrics>,
    gain: Arc<RwLock<AudioGainParams>>,
    stop_flag: Arc<AtomicBool>,
    quit_rx: pipewire::channel::Receiver<()>,
    ready_tx: std::sync::mpsc::Sender<Result<()>>,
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

    let mainloop = MainLoopRc::new(None)
        .map_err(|e| AudioError::PipeWire(format!("MainLoop failed: {e}")))?;
    let context = ContextRc::new(&mainloop, None)
        .map_err(|e| AudioError::PipeWire(format!("Context failed: {e}")))?;
    let core = context
        .connect_rc(None)
        .map_err(|e| AudioError::PipeWire(format!("PipeWire connect failed: {e}")))?;

    let ml_quit = mainloop.clone();
    let _quit_attach = quit_rx.attach(mainloop.loop_(), move |_| {
        ml_quit.quit();
    });

    // Register a real Audio/Source node in the PipeWire graph!
    let props = properties! {
        *keys::MEDIA_TYPE => "Audio",
        *keys::MEDIA_CLASS => "Audio/Source",
        *keys::MEDIA_ROLE => "Communication",
        *keys::APP_NAME => "WaveLink",
        *keys::NODE_NAME => "wavelink-virtual-mic",
        *keys::NODE_DESCRIPTION => "WaveLink Virtual Microphone",
        *keys::NODE_VIRTUAL => "true",
        *keys::AUDIO_CHANNELS => config.channels.to_string(),
        *keys::NODE_LATENCY => format!("{}/{}", config.pcm_frame_samples_per_channel(), config.sample_rate),
    };

    let stream = StreamBox::new(&core, "WaveLink Virtual Microphone", props)
        .map_err(|e| AudioError::PipeWire(format!("virtual mic StreamBox::new failed: {e}")))?;

    let channels = config.channels as usize;
    let stride = channels * std::mem::size_of::<f32>();
    let frame_samples_per_ch = config.pcm_frame_samples_per_channel();

    let _listener = stream
        .add_local_listener_with_user_data(consumer)
        .state_changed(|_, _, old, new| {
            info!("PipeWire Virtual Microphone state: {:?} -> {:?}", old, new);
        })
        .process(move |stream, cons| {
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
            let Some(slice) = data.data() else {
                return;
            };

            let max_frames = slice.len() / stride;
            let requested = frame_samples_per_ch.min(max_frames);
            let n_samples = requested * channels;
            let mut temp = vec![0.0f32; n_samples];
            let read_count = cons.pop_slice(&mut temp);
            if read_count < n_samples {
                // Fill remaining with silence on underrun
                temp[read_count..].fill(0.0);
                if read_count == 0 {
                    metrics.inc_underrun();
                }
            }
            let params = *gain.read();
            let (rms, clipped) = process_pcm_f32(&mut temp, params);
            metrics.set_output_rms(rms);
            if clipped {
                metrics.inc_clipping();
            }

            for (i, sample) in temp.iter().enumerate() {
                let b = sample.to_ne_bytes();
                slice[i * 4..i * 4 + 4].copy_from_slice(&b);
            }
            let chunk = data.chunk_mut();
            *chunk.offset_mut() = 0;
            *chunk.stride_mut() = stride as i32;
            *chunk.size_mut() = (n_samples * 4) as u32;
        })
        .register()
        .map_err(|e| AudioError::PipeWire(format!("virtual mic listener failed: {e}")))?;

    let mut audio_info = AudioInfoRaw::new();
    audio_info.set_format(AudioFormat::F32LE);
    audio_info.set_rate(config.sample_rate);
    audio_info.set_channels(config.channels as u32);

    let obj = Object {
        type_: SpaTypes::ObjectParamFormat.as_raw(),
        id: ParamType::EnumFormat.as_raw(),
        properties: audio_info.into(),
    };
    let pod_bytes: Vec<u8> = PodSerializer::serialize(Cursor::new(Vec::new()), &Value::Object(obj))
        .map_err(|e| AudioError::PipeWire(format!("SPA Pod serialize failed: {e:?}")))?
        .0
        .into_inner();
    let mut params = [Pod::from_bytes(&pod_bytes)
        .ok_or_else(|| AudioError::PipeWire("invalid SPA Pod".into()))?];

    stream
        .connect(
            Direction::Output,
            None,
            StreamFlags::MAP_BUFFERS | StreamFlags::RT_PROCESS,
            &mut params,
        )
        .map_err(|e| AudioError::PipeWire(format!("virtual mic connect failed: {e}")))?;

    let _ = ready_tx.send(Ok(()));
    info!("PipeWire Virtual Microphone node 'WaveLink Virtual Microphone' active");
    mainloop.run();
    Ok(())
}

/// Cross-platform CPAL audio output sink (plays received Android audio to desktop speakers/headphones).
pub struct CpalAudioOutput {
    producer: ringbuf::HeapProd<f32>,
    gain: Arc<RwLock<AudioGainParams>>,
    _stream: Option<cpal::Stream>,
}

// Safety: cpal::Stream on Linux ALSA/PipeWire is held only for Drop lifecycle and not shared concurrently.
unsafe impl Send for CpalAudioOutput {}

impl CpalAudioOutput {
    pub fn start(
        config: AudioConfig,
        preferred_device_name: Option<&str>,
        metrics: Arc<AudioMetrics>,
    ) -> Result<Self> {
        config.validate()?;
        let host = cpal::default_host();
        let device = if let Some(target) = preferred_device_name {
            host.output_devices()
                .ok()
                .and_then(|mut devs| {
                    devs.find(|d| d.name().map(|n| n.contains(target)).unwrap_or(false))
                })
                .or_else(|| host.default_output_device())
        } else {
            host.default_output_device()
        }
        .ok_or_else(|| AudioError::DeviceUnavailable("no audio output device available".into()))?;

        let stream_config = cpal::StreamConfig {
            channels: config.channels as u16,
            sample_rate: cpal::SampleRate(config.sample_rate),
            buffer_size: cpal::BufferSize::Default,
        };

        let rb_cap = (config.sample_rate as usize) * (config.channels as usize) / 2;
        let rb = HeapRb::<f32>::new(rb_cap.max(4096));
        let (producer, mut consumer) = rb.split();
        let gain = Arc::new(RwLock::new(AudioGainParams::default()));
        let gain_cb = Arc::clone(&gain);

        let stream = device
            .build_output_stream(
                &stream_config,
                move |data: &mut [f32], _| {
                    let read = consumer.pop_slice(data);
                    if read < data.len() {
                        data[read..].fill(0.0);
                        if read == 0 {
                            metrics.inc_underrun();
                        }
                    }
                    let params = *gain_cb.read();
                    let (rms, clipped) = process_pcm_f32(data, params);
                    metrics.set_output_rms(rms);
                    if clipped {
                        metrics.inc_clipping();
                    }
                },
                move |err| {
                    error!("CPAL output stream error: {err}");
                },
                None,
            )
            .map_err(|e| AudioError::DeviceUnavailable(format!("CPAL stream build failed: {e}")))?;

        stream
            .play()
            .map_err(|e| AudioError::StreamInterrupted(format!("CPAL stream play failed: {e}")))?;

        info!(
            "CPAL desktop audio playback started ({} Hz, {} ch)",
            config.sample_rate, config.channels
        );
        Ok(Self {
            producer,
            gain,
            _stream: Some(stream),
        })
    }
}

impl AudioPlaybackSink for CpalAudioOutput {
    fn write_samples(&mut self, pcm_f32: &[f32]) {
        let _ = self.producer.push_slice(pcm_f32);
    }

    fn set_gain(&self, params: AudioGainParams) {
        *self.gain.write() = params;
    }

    fn stop(&mut self) {
        self._stream = None;
    }
}
