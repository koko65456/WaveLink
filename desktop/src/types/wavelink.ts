export type Platform = "linux" | "android" | "windows" | "macos";

export type Capability =
  | "sys_cap"
  | "mic_cap"
  | "app_cap"
  | "play"
  | "virt_mic"
  | "duplex";

export type DeviceAvailability =
  | "available"
  | "connecting"
  | "connected"
  | "busy"
  | "unavailable";

export type StreamMode =
  | "desktop_to_android"
  | "android_mic_to_desktop"
  | "android_audio_to_desktop"
  | "desktop_mic_to_android"
  | "two_way";

export type LatencyPreset = "low_latency" | "balanced" | "high_quality" | "custom";

export type EngineState =
  | "idle"
  | "starting"
  | "streaming"
  | "paused"
  | "reconnecting"
  | "error";

export interface AudioConfig {
  sample_rate: 16000 | 24000 | 44100 | 48000;
  channels: 1 | 2;
  bitrate_bps: 32000 | 64000 | 96000 | 128000 | 192000 | 256000;
  frame_duration_ms: 10 | 20;
  preset: LatencyPreset;
  custom_buffer_ms: number | null;
  auto_bitrate: boolean;
}

export interface DiscoveredDevice {
  device_id: string;
  device_name: string;
  platform: Platform;
  app_version: string;
  protocol_version: number;
  capabilities: Capability[];
  address: string;
  control_port: number;
  identity_fingerprint: string;
  availability: DeviceAvailability;
  discovered_via: "mdns" | "udp_fallback";
  last_seen_unix: number;
}

export interface TrustedDevice {
  device_id: string;
  device_name: string;
  custom_alias: string | null;
  platform: Platform;
  identity_pubkey_b64: string;
  fingerprint: string;
  trusted_at_unix: number;
  last_connected_unix: number | null;
  auto_connect: boolean;
  revoked: boolean;
}

export interface NetworkInterfaceInfo {
  name: string;
  kind: "wifi" | "ethernet" | "vpn" | "other" | "disconnected";
  ipv4: string;
  netmask: string;
  broadcast: string | null;
}

export interface NetworkStatusSnapshot {
  connected: boolean;
  primary_kind: "wifi" | "ethernet" | "vpn" | "other" | "disconnected";
  primary_interface: string | null;
  diagnostic_ipv4: string | null;
  vpn_detected: boolean;
  interfaces: NetworkInterfaceInfo[];
  warnings: string[];
}

export interface AudioDeviceInfo {
  id: string;
  node_id: number;
  name: string;
  description: string;
  kind: "output_sink" | "input_source" | "virtual_output" | "virtual_input";
  is_default: boolean;
  is_virtual: boolean;
  is_wavelink_device: boolean;
}

export interface AudioDeviceSnapshot {
  backend: string;
  available: boolean;
  error_message: string | null;
  default_output_id: string | null;
  default_input_id: string | null;
  outputs: AudioDeviceInfo[];
  inputs: AudioDeviceInfo[];
}

export interface AudioMetricsSnapshot {
  engine_state: EngineState;
  latency_ms: number;
  jitter_ms: number;
  packet_loss_percent: number;
  current_bitrate_bps: number;
  buffer_size_ms: number;
  audio_underruns: number;
  clipping_events: number;
  packets_sent: number;
  packets_received: number;
  packets_lost: number;
  packets_late_dropped: number;
  plc_frames_generated: number;
  input_level_rms: number;
  output_level_rms: number;
  uptime_secs: number;
}

export interface ActiveSessionInfo {
  peer_device_id: string;
  peer_name: string;
  peer_platform: Platform;
  mode: StreamMode | null;
  streaming: boolean;
  paused: boolean;
  volume: number;
  gain_db: number;
  muted: boolean;
  reverse_volume: number;
  reverse_muted: boolean;
  audio_config: AudioConfig;
}

export interface PendingPairingPrompt {
  session_id_hex: string;
  peer_device_id: string;
  peer_name: string;
  peer_platform: Platform;
  pairing_code: string;
  sas_code: string;
  expires_in_secs: number;
}

export interface DesktopSettings {
  device_name: string;
  theme: "dark" | "light";
  language: "en" | "ar";
  launch_on_startup: boolean;
  minimize_to_tray: boolean;
  udp_fallback_discovery: boolean;
  selected_capture_device: string | null;
  selected_playback_device: string | null;
  preferred_mode: StreamMode;
  audio_config: AudioConfig;
}

export type WebAudioSource = "system_audio" | "desktop_mic";

export interface WebListenerInfo {
  id: number;
  label: string;
  ip: string;
  listening: boolean;
  approved: boolean;
  verify_code: string;
  connected_secs: number;
}

export interface WebBridgeStatus {
  enabled: boolean;
  running: boolean;
  port: number;
  source: WebAudioSource;
  mute_desktop_speakers: boolean;
  require_approval: boolean;
  max_listeners: number;
  e2e_encrypted: boolean;
  streaming: boolean;
  paused: boolean;
  volume: number;
  muted: boolean;
  access_code: string;
  selected_ip: string | null;
  available_ips: string[];
  primary_url: string | null;
  display_url: string | null;
  qr_svg: string | null;
  listeners: WebListenerInfo[];
}

export interface AppOverviewSnapshot {
  device_id: string;
  device_name: string;
  fingerprint: string;
  control_port: number;
  mdns_active: boolean;
  network: NetworkStatusSnapshot;
  discovered_devices: DiscoveredDevice[];
  trusted_devices: TrustedDevice[];
  audio_devices: AudioDeviceSnapshot;
  active_session: ActiveSessionInfo | null;
  metrics: AudioMetricsSnapshot;
  pending_pairing: PendingPairingPrompt | null;
  web_bridge: WebBridgeStatus;
  settings: DesktopSettings;
}
