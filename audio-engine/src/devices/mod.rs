//! `AudioDeviceManager`: Cross-platform audio device discovery.
//! - Linux: Native PipeWire graph enumeration (`pipewire 0.10`), with automatic CPAL fallback on legacy ALSA/PulseAudio systems.
//! - Windows: Native WASAPI device enumeration via CPAL.
//! - macOS: Native CoreAudio device enumeration via CPAL.

use crate::error::Result;
use cpal::traits::{DeviceTrait, HostTrait};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioDeviceKind {
    OutputSink,
    InputSource,
    VirtualOutput,
    VirtualInput,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioDeviceInfo {
    pub id: String,
    pub node_id: u32,
    pub name: String,
    pub description: String,
    pub kind: AudioDeviceKind,
    pub is_default: bool,
    pub is_virtual: bool,
    pub is_wavelink_device: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AudioDeviceSnapshot {
    pub backend: String,
    pub available: bool,
    pub error_message: Option<String>,
    pub default_output_id: Option<String>,
    pub default_input_id: Option<String>,
    pub outputs: Vec<AudioDeviceInfo>,
    pub inputs: Vec<AudioDeviceInfo>,
}

pub struct AudioDeviceManager;

impl AudioDeviceManager {
    /// Queries real audio inputs, outputs, defaults, and virtual devices for the current OS.
    pub fn list_devices() -> Result<AudioDeviceSnapshot> {
        #[cfg(target_os = "linux")]
        {
            match list_pipewire_devices() {
                Ok(snap) => return Ok(snap),
                Err(pw_err) => {
                    tracing::warn!(
                        "PipeWire enumeration unavailable ({pw_err}); falling back to CPAL/ALSA"
                    );
                    return Ok(list_cpal_devices("ALSA / PulseAudio (CPAL Fallback)"));
                }
            }
        }

        #[cfg(target_os = "windows")]
        {
            Ok(list_cpal_devices("Windows WASAPI"))
        }

        #[cfg(target_os = "macos")]
        {
            Ok(list_cpal_devices("macOS CoreAudio"))
        }

        #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
        {
            Ok(list_cpal_devices("CPAL"))
        }
    }
}

/// Cross-platform CPAL enumeration (WASAPI on Windows, CoreAudio on macOS, ALSA fallback on Linux).
pub fn list_cpal_devices(backend_label: &str) -> AudioDeviceSnapshot {
    let host = cpal::default_host();
    let default_out_name = host.default_output_device().and_then(|d| d.name().ok());
    let default_in_name = host.default_input_device().and_then(|d| d.name().ok());

    let mut outputs = Vec::new();
    let mut inputs = Vec::new();
    let mut next_id = 1u32;

    if let Ok(devs) = host.output_devices() {
        for dev in devs {
            let Ok(name) = dev.name() else { continue };
            let is_default = default_out_name.as_deref() == Some(name.as_str());
            let is_virtual = is_virtual_device_name(&name);
            let is_wavelink = name.to_ascii_lowercase().contains("wavelink");
            outputs.push(AudioDeviceInfo {
                id: name.clone(),
                node_id: next_id,
                description: name.clone(),
                name,
                kind: if is_virtual {
                    AudioDeviceKind::VirtualOutput
                } else {
                    AudioDeviceKind::OutputSink
                },
                is_default,
                is_virtual,
                is_wavelink_device: is_wavelink,
            });
            next_id += 1;
        }
    }

    if let Ok(devs) = host.input_devices() {
        for dev in devs {
            let Ok(name) = dev.name() else { continue };
            let is_default = default_in_name.as_deref() == Some(name.as_str());
            let is_virtual = is_virtual_device_name(&name);
            let is_wavelink = name.to_ascii_lowercase().contains("wavelink");
            inputs.push(AudioDeviceInfo {
                id: name.clone(),
                node_id: next_id,
                description: name.clone(),
                name,
                kind: if is_virtual {
                    AudioDeviceKind::VirtualInput
                } else {
                    AudioDeviceKind::InputSource
                },
                is_default,
                is_virtual,
                is_wavelink_device: is_wavelink,
            });
            next_id += 1;
        }
    }

    outputs.sort_by(|a, b| b.is_default.cmp(&a.is_default).then(a.description.cmp(&b.description)));
    inputs.sort_by(|a, b| b.is_default.cmp(&a.is_default).then(a.description.cmp(&b.description)));

    let available = !outputs.is_empty() || !inputs.is_empty();
    AudioDeviceSnapshot {
        backend: backend_label.to_string(),
        available,
        error_message: if available {
            None
        } else {
            Some(format!("No audio devices detected on {backend_label}."))
        },
        default_output_id: default_out_name,
        default_input_id: default_in_name,
        outputs,
        inputs,
    }
}

fn is_virtual_device_name(name: &str) -> bool {
    let l = name.to_ascii_lowercase();
    l.contains("virtual")
        || l.contains("blackhole")
        || l.contains("vb-audio")
        || l.contains("cable")
        || l.contains("loopback")
        || l.contains("soundflower")
        || l.contains("voicemeeter")
        || l.contains("wavelink")
}

#[cfg(target_os = "linux")]
fn list_pipewire_devices() -> Result<AudioDeviceSnapshot> {
    use crate::error::AudioError;
    use pipewire as pw;
    use pw::context::ContextRc;
    use pw::main_loop::MainLoopRc;
    use pw::metadata::Metadata;
    use pw::types::ObjectType;
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::rc::Rc;

    pw::init();

    let mainloop = MainLoopRc::new(None)
        .map_err(|e| AudioError::PipeWire(format!("MainLoop init failed: {e}")))?;
    let context = ContextRc::new(&mainloop, None)
        .map_err(|e| AudioError::PipeWire(format!("PipeWire Context failed: {e}")))?;
    let core = context.connect_rc(None).map_err(|e| {
        AudioError::PipeWire(format!(
            "Cannot connect to PipeWire daemon (is pipewire running?): {e}"
        ))
    })?;
    let registry = core
        .get_registry_rc()
        .map_err(|e| AudioError::PipeWire(format!("PipeWire registry failed: {e}")))?;

    let nodes: Rc<RefCell<HashMap<u32, AudioDeviceInfo>>> =
        Rc::new(RefCell::new(HashMap::new()));
    let default_sink_name: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
    let default_source_name: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
    let metadata_proxies: Rc<RefCell<Vec<(Metadata, pw::metadata::MetadataListener)>>> =
        Rc::new(RefCell::new(Vec::new()));

    let nodes_ref = Rc::clone(&nodes);
    let default_sink_ref = Rc::clone(&default_sink_name);
    let default_source_ref = Rc::clone(&default_source_name);
    let proxies_ref = Rc::clone(&metadata_proxies);
    let registry_clone = registry.clone();

    let _reg_listener = registry
        .add_listener_local()
        .global(move |global| match global.type_ {
            ObjectType::Node => {
                let Some(props) = global.props else {
                    return;
                };
                let Some(media_class) = props.get("media.class") else {
                    return;
                };
                let node_name = props.get("node.name").unwrap_or("").to_string();
                if node_name.is_empty() {
                    return;
                }
                let description = props
                    .get("node.description")
                    .or_else(|| props.get("node.nick"))
                    .unwrap_or(&node_name)
                    .to_string();

                let is_wavelink = node_name.contains("wavelink")
                    || description.to_ascii_lowercase().contains("wavelink");
                let is_virtual = props.get("node.virtual").map(|v| v == "true").unwrap_or(false)
                    || media_class.contains("Virtual")
                    || props.get("factory.name").map(|f| f.contains("null")).unwrap_or(false)
                    || is_wavelink;

                let kind = match media_class {
                    "Audio/Sink" => {
                        if is_virtual {
                            AudioDeviceKind::VirtualOutput
                        } else {
                            AudioDeviceKind::OutputSink
                        }
                    }
                    "Audio/Source" | "Audio/Source/Virtual" => {
                        if is_virtual {
                            AudioDeviceKind::VirtualInput
                        } else {
                            AudioDeviceKind::InputSource
                        }
                    }
                    _ => return,
                };

                nodes_ref.borrow_mut().insert(
                    global.id,
                    AudioDeviceInfo {
                        id: node_name.clone(),
                        node_id: global.id,
                        name: node_name,
                        description,
                        kind,
                        is_default: false,
                        is_virtual,
                        is_wavelink_device: is_wavelink,
                    },
                );
            }
            ObjectType::Metadata => {
                let Some(props) = global.props else {
                    return;
                };
                if props.get("metadata.name") != Some("default") {
                    return;
                }
                if let Ok(meta) = registry_clone.bind::<Metadata, _>(global) {
                    let ds = Rc::clone(&default_sink_ref);
                    let dsrc = Rc::clone(&default_source_ref);
                    let listener = meta
                        .add_listener_local()
                        .property(move |_subject, key, _type, value| {
                            if let (Some(k), Some(v)) = (key, value) {
                                if k == "default.audio.sink" {
                                    if let Some(name) = extract_json_name_field(v) {
                                        *ds.borrow_mut() = Some(name);
                                    }
                                } else if k == "default.audio.source" {
                                    if let Some(name) = extract_json_name_field(v) {
                                        *dsrc.borrow_mut() = Some(name);
                                    }
                                }
                            }
                            0
                        })
                        .register();
                    proxies_ref.borrow_mut().push((meta, listener));
                }
            }
            _ => {}
        })
        .register();

    let pending_sync = core
        .sync(0)
        .map_err(|e| AudioError::PipeWire(format!("PipeWire sync failed: {e}")))?;
    let ml_quit = mainloop.clone();
    let sync_stage = Rc::new(RefCell::new(0u8));
    let sync_stage_cb = Rc::clone(&sync_stage);
    let pending_rc = Rc::new(RefCell::new(pending_sync));
    let pending_cb = Rc::clone(&pending_rc);
    let core_cb = core.clone();

    let _core_listener = core
        .add_listener_local()
        .done(move |_id, seq| {
            if seq == *pending_cb.borrow() {
                let mut stage = sync_stage_cb.borrow_mut();
                if *stage == 0 {
                    *stage = 1;
                    if let Ok(next_seq) = core_cb.sync(0) {
                        *pending_cb.borrow_mut() = next_seq;
                    } else {
                        ml_quit.quit();
                    }
                } else {
                    ml_quit.quit();
                }
            }
        })
        .register();

    mainloop.run();

    let def_sink = default_sink_name.borrow().clone();
    let def_src = default_source_name.borrow().clone();

    let mut outputs = Vec::new();
    let mut inputs = Vec::new();

    for mut dev in nodes.borrow().values().cloned() {
        match dev.kind {
            AudioDeviceKind::OutputSink | AudioDeviceKind::VirtualOutput => {
                if def_sink.as_deref() == Some(dev.name.as_str()) {
                    dev.is_default = true;
                }
                outputs.push(dev);
            }
            AudioDeviceKind::InputSource | AudioDeviceKind::VirtualInput => {
                if def_src.as_deref() == Some(dev.name.as_str()) {
                    dev.is_default = true;
                }
                inputs.push(dev);
            }
        }
    }

    outputs.sort_by(|a, b| b.is_default.cmp(&a.is_default).then(a.description.cmp(&b.description)));
    inputs.sort_by(|a, b| b.is_default.cmp(&a.is_default).then(a.description.cmp(&b.description)));

    Ok(AudioDeviceSnapshot {
        backend: "PipeWire".into(),
        available: true,
        error_message: None,
        default_output_id: def_sink,
        default_input_id: def_src,
        outputs,
        inputs,
    })
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn extract_json_name_field(raw: &str) -> Option<String> {
    let val: serde_json::Value = serde_json::from_str(raw).ok()?;
    val.get("name")?.as_str().map(|s| s.to_string())
}

/// Switches PipeWire/WirePlumber's configured default audio sink by `node.name`.
#[cfg(target_os = "linux")]
pub fn set_pipewire_default_sink(sink_name: &str) -> Result<()> {
    use crate::error::AudioError;
    use pipewire as pw;
    use pw::context::ContextRc;
    use pw::main_loop::MainLoopRc;
    use pw::metadata::Metadata;
    use pw::types::ObjectType;
    use std::cell::RefCell;
    use std::rc::Rc;

    pw::init();

    let mainloop = MainLoopRc::new(None)
        .map_err(|e| AudioError::PipeWire(format!("MainLoop init failed: {e}")))?;
    let context = ContextRc::new(&mainloop, None)
        .map_err(|e| AudioError::PipeWire(format!("PipeWire Context failed: {e}")))?;
    let core = context
        .connect_rc(None)
        .map_err(|e| AudioError::PipeWire(format!("PipeWire connect failed: {e}")))?;
    let registry = core
        .get_registry_rc()
        .map_err(|e| AudioError::PipeWire(format!("PipeWire registry failed: {e}")))?;

    let target_json = serde_json::json!({ "name": sink_name }).to_string();
    let meta_applied = Rc::new(RefCell::new(false));
    let meta_proxies: Rc<RefCell<Vec<Metadata>>> = Rc::new(RefCell::new(Vec::new()));

    let applied_cb = Rc::clone(&meta_applied);
    let proxies_cb = Rc::clone(&meta_proxies);
    let reg_cb = registry.clone();

    let _reg_listener = registry
        .add_listener_local()
        .global(move |global| {
            if global.type_ != ObjectType::Metadata {
                return;
            }
            let Some(props) = global.props else {
                return;
            };
            if props.get("metadata.name") != Some("default") {
                return;
            }
            if let Ok(meta) = reg_cb.bind::<Metadata, _>(global) {
                meta.set_property(
                    0,
                    "default.configured.audio.sink",
                    Some("Spa:String:JSON"),
                    Some(&target_json),
                );
                *applied_cb.borrow_mut() = true;
                proxies_cb.borrow_mut().push(meta);
            }
        })
        .register();

    let pending_sync = core
        .sync(0)
        .map_err(|e| AudioError::PipeWire(format!("PipeWire sync failed: {e}")))?;
    let ml_quit = mainloop.clone();
    let sync_stage = Rc::new(RefCell::new(0u8));
    let stage_cb = Rc::clone(&sync_stage);
    let pending_rc = Rc::new(RefCell::new(pending_sync));
    let pending_cb = Rc::clone(&pending_rc);
    let core_cb = core.clone();

    let _core_listener = core
        .add_listener_local()
        .done(move |_id, seq| {
            if seq == *pending_cb.borrow() {
                let mut stage = stage_cb.borrow_mut();
                if *stage == 0 {
                    *stage = 1;
                    if let Ok(next_seq) = core_cb.sync(0) {
                        *pending_cb.borrow_mut() = next_seq;
                    } else {
                        ml_quit.quit();
                    }
                } else {
                    ml_quit.quit();
                }
            }
        })
        .register();

    mainloop.run();

    if *meta_applied.borrow() {
        Ok(())
    } else {
        Err(AudioError::PipeWire(
            "PipeWire 'default' metadata object not found (is WirePlumber running?)".into(),
        ))
    }
}

/// Returns the current default PipeWire output sink `node.name`, preferring a real hardware sink
/// if the current default is already WaveLink's own virtual speaker.
#[cfg(target_os = "linux")]
pub fn pick_restore_sink_name() -> Option<String> {
    let snap = list_pipewire_devices().ok()?;
    if let Some(ref def) = snap.default_output_id {
        if def != "wavelink-virtual-speaker" {
            return Some(def.clone());
        }
    }
    snap.outputs
        .iter()
        .find(|d| !d.is_virtual && d.name != "wavelink-virtual-speaker")
        .or_else(|| snap.outputs.iter().find(|d| d.name != "wavelink-virtual-speaker"))
        .map(|d| d.name.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_pipewire_default_metadata_json() {
        assert_eq!(
            extract_json_name_field(r#"{"name":"alsa_output.pci-0000_03_00.6.analog-stereo"}"#),
            Some("alsa_output.pci-0000_03_00.6.analog-stereo".to_string())
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn enumerates_real_pipewire_devices_when_daemon_running() {
        if std::path::Path::new(&format!(
            "/run/user/{}/pipewire-0",
            std::env::var("UID").unwrap_or_else(|_| "1000".into())
        ))
        .exists()
        {
            let snap = AudioDeviceManager::list_devices().expect("PipeWire enumeration failed");
            assert_eq!(snap.backend, "PipeWire");
            assert!(snap.available);
            assert!(!snap.outputs.is_empty() || !snap.inputs.is_empty());
        }
    }
}
