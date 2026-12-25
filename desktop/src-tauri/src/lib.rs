mod settings;
mod state;
mod web_bridge;

use settings::DesktopSettings;
use state::{AppOverviewSnapshot, DesktopController};
use web_bridge::WebAudioSource;
use std::sync::Arc;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{Manager, State, WindowEvent};
use tracing_subscriber::EnvFilter;
use wavelink_audio::AudioDeviceSnapshot;
use wavelink_protocol::{AudioConfig, StreamMode};

#[tauri::command]
fn get_app_overview(ctrl: State<'_, Arc<DesktopController>>) -> AppOverviewSnapshot {
    ctrl.overview_snapshot()
}

#[tauri::command]
fn refresh_audio_devices(
    ctrl: State<'_, Arc<DesktopController>>,
) -> Result<AudioDeviceSnapshot, String> {
    ctrl.refresh_audio_devices()
}

#[tauri::command]
fn start_streaming(
    ctrl: State<'_, Arc<DesktopController>>,
    mode: StreamMode,
    config: AudioConfig,
) -> Result<(), String> {
    ctrl.start_streaming(mode, config)
}

#[tauri::command]
fn stop_streaming(ctrl: State<'_, Arc<DesktopController>>) -> Result<(), String> {
    ctrl.stop_streaming()
}

#[tauri::command]
fn set_stream_paused(ctrl: State<'_, Arc<DesktopController>>, paused: bool) -> Result<(), String> {
    ctrl.set_stream_paused(paused)
}

#[tauri::command]
fn set_primary_audio_controls(
    ctrl: State<'_, Arc<DesktopController>>,
    volume: f32,
    gain_db: f32,
    muted: bool,
) -> Result<(), String> {
    ctrl.set_primary_audio_controls(volume, gain_db, muted)
}

#[tauri::command]
fn set_reverse_audio_controls(
    ctrl: State<'_, Arc<DesktopController>>,
    volume: f32,
    muted: bool,
) -> Result<(), String> {
    ctrl.set_reverse_audio_controls(volume, muted)
}

#[tauri::command]
fn update_audio_config(
    ctrl: State<'_, Arc<DesktopController>>,
    config: AudioConfig,
) -> Result<(), String> {
    ctrl.update_audio_config(config)
}

#[tauri::command]
fn disconnect_session(ctrl: State<'_, Arc<DesktopController>>) -> Result<(), String> {
    ctrl.disconnect_session()
}

#[tauri::command]
fn respond_to_pairing(
    ctrl: State<'_, Arc<DesktopController>>,
    session_id_hex: String,
    approve: bool,
) -> Result<(), String> {
    ctrl.respond_to_pairing(&session_id_hex, approve)
}

#[tauri::command]
fn rename_trusted_device(
    ctrl: State<'_, Arc<DesktopController>>,
    device_id: String,
    alias: String,
) -> Result<(), String> {
    ctrl.rename_trusted_device(&device_id, alias)
}

#[tauri::command]
fn set_trusted_auto_connect(
    ctrl: State<'_, Arc<DesktopController>>,
    device_id: String,
    enabled: bool,
) -> Result<(), String> {
    ctrl.set_trusted_auto_connect(&device_id, enabled)
}

#[tauri::command]
fn revoke_trusted_device(
    ctrl: State<'_, Arc<DesktopController>>,
    device_id: String,
) -> Result<(), String> {
    ctrl.revoke_trusted_device(&device_id)
}

#[tauri::command]
fn remove_trusted_device(
    ctrl: State<'_, Arc<DesktopController>>,
    device_id: String,
) -> Result<(), String> {
    ctrl.remove_trusted_device(&device_id)
}

#[tauri::command]
fn update_settings(
    ctrl: State<'_, Arc<DesktopController>>,
    settings: DesktopSettings,
) -> Result<(), String> {
    ctrl.update_settings(settings)
}

#[tauri::command]
fn set_web_bridge_enabled(ctrl: State<'_, Arc<DesktopController>>, enabled: bool) {
    ctrl.set_web_bridge_enabled(enabled);
}

#[tauri::command]
fn set_web_bridge_source(
    ctrl: State<'_, Arc<DesktopController>>,
    source: WebAudioSource,
) -> Result<(), String> {
    ctrl.set_web_bridge_source(source)
}

#[tauri::command]
fn set_web_bridge_mute_laptop(
    ctrl: State<'_, Arc<DesktopController>>,
    mute_laptop: bool,
) -> Result<(), String> {
    ctrl.set_web_bridge_mute_laptop(mute_laptop)
}

#[tauri::command]
fn set_web_bridge_require_approval(ctrl: State<'_, Arc<DesktopController>>, require: bool) {
    ctrl.set_web_bridge_require_approval(require);
}

#[tauri::command]
fn set_web_bridge_max_listeners(ctrl: State<'_, Arc<DesktopController>>, max: usize) {
    ctrl.set_web_bridge_max_listeners(max);
}

#[tauri::command]
fn approve_web_listener(
    ctrl: State<'_, Arc<DesktopController>>,
    listener_id: u64,
    approve: bool,
) {
    ctrl.approve_web_listener(listener_id, approve);
}

#[tauri::command]
fn set_web_bridge_ip(ctrl: State<'_, Arc<DesktopController>>, ip: Option<String>) {
    ctrl.set_web_bridge_ip(ip);
}

#[tauri::command]
fn rotate_web_bridge_qr(ctrl: State<'_, Arc<DesktopController>>) {
    ctrl.rotate_web_bridge_qr();
}

#[tauri::command]
fn kick_web_listener(ctrl: State<'_, Arc<DesktopController>>, listener_id: u64) {
    ctrl.kick_web_listener(listener_id);
}

#[tauri::command]
fn set_web_bridge_paused(ctrl: State<'_, Arc<DesktopController>>, paused: bool) {
    ctrl.set_web_bridge_paused(paused);
}

#[tauri::command]
fn set_web_bridge_audio_controls(
    ctrl: State<'_, Arc<DesktopController>>,
    volume: f32,
    muted: bool,
) {
    ctrl.set_web_bridge_audio_controls(volume, muted);
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .try_init();

    let controller = DesktopController::initialize().expect("WaveLink initialization failed");
    // Single-instance guard: if WaveLink is already running (e.g. in tray), bring it to front and exit cleanly.
    if controller.check_or_register_single_instance() {
        return;
    }
    let ctrl_for_setup = Arc::clone(&controller);
    let ctrl_for_win = Arc::clone(&controller);
    let ctrl_for_tray = Arc::clone(&controller);

    tauri::Builder::default()
        .manage(controller)
        .setup(move |app| {
            // System Tray with Open Dashboard, Disconnect, Quit
            let open_item = MenuItem::with_id(app, "open", "Open WaveLink Dashboard", true, None::<&str>)?;
            let disconnect_item = MenuItem::with_id(app, "disconnect", "Disconnect Active Device", true, None::<&str>)?;
            let quit_item = MenuItem::with_id(app, "quit", "Quit WaveLink", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&open_item, &disconnect_item, &quit_item])?;

            let mut tray_builder = TrayIconBuilder::new()
                .menu(&menu)
                .tooltip("WaveLink — Your Sound. Everywhere.")
                .on_menu_event(move |app, event| match event.id.as_ref() {
                    "open" => {
                        if let Some(w) = app.get_webview_window("main") {
                            let _ = w.show();
                            let _ = w.set_focus();
                        }
                    }
                    "disconnect" => {
                        let _ = ctrl_for_tray.disconnect_session();
                    }
                    "quit" => {
                        ctrl_for_tray.shutdown();
                        app.exit(0);
                    }
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        if let Some(w) = tray.app_handle().get_webview_window("main") {
                            let _ = w.show();
                            let _ = w.set_focus();
                        }
                    }
                });

            if let Some(icon) = app.default_window_icon().cloned() {
                tray_builder = tray_builder.icon(icon);
            }
            let _ = tray_builder.build(app)?;

            // Start WaveLink LAN discovery + TCP control server
            ctrl_for_setup.start_services(app.handle().clone());
            Ok(())
        })
        .on_window_event(move |window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                if ctrl_for_win.minimize_to_tray_enabled() {
                    api.prevent_close();
                    let _ = window.hide();
                } else {
                    ctrl_for_win.shutdown();
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_app_overview,
            refresh_audio_devices,
            start_streaming,
            stop_streaming,
            set_stream_paused,
            set_primary_audio_controls,
            set_reverse_audio_controls,
            update_audio_config,
            disconnect_session,
            respond_to_pairing,
            rename_trusted_device,
            set_trusted_auto_connect,
            revoke_trusted_device,
            remove_trusted_device,
            update_settings,
            set_web_bridge_enabled,
            set_web_bridge_source,
            set_web_bridge_mute_laptop,
            set_web_bridge_require_approval,
            set_web_bridge_max_listeners,
            approve_web_listener,
            set_web_bridge_ip,
            rotate_web_bridge_qr,
            kick_web_listener,
            set_web_bridge_paused,
            set_web_bridge_audio_controls,
        ])
        .run(tauri::generate_context!())
        .expect("error while running WaveLink Desktop");
}
