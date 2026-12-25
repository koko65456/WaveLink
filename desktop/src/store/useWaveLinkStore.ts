import { create } from "zustand";
import { invoke } from "@tauri-apps/api/core";
import { listen, UnlistenFn } from "@tauri-apps/api/event";
import type {
  AppOverviewSnapshot,
  AudioConfig,
  DesktopSettings,
  StreamMode,
  WebAudioSource,
} from "../types/wavelink";

export type NavTab =
  | "dashboard"
  | "audio_devices"
  | "streaming"
  | "trusted_devices"
  | "diagnostics"
  | "settings";

interface WaveLinkStore {
  tab: NavTab;
  overview: AppOverviewSnapshot | null;
  loading: boolean;
  error: string | null;
  setTab: (tab: NavTab) => void;
  clearError: () => void;
  init: () => Promise<() => void>;
  refreshOverview: () => Promise<void>;
  refreshAudioDevices: () => Promise<void>;
  startStreaming: (mode: StreamMode, config: AudioConfig) => Promise<void>;
  stopStreaming: () => Promise<void>;
  setPaused: (paused: boolean) => Promise<void>;
  setPrimaryAudioControls: (volume: number, gainDb: number, muted: boolean) => Promise<void>;
  setReverseAudioControls: (volume: number, muted: boolean) => Promise<void>;
  updateAudioConfig: (config: AudioConfig) => Promise<void>;
  disconnectSession: () => Promise<void>;
  respondToPairing: (sessionIdHex: string, approve: boolean) => Promise<void>;
  renameTrustedDevice: (deviceId: string, alias: string) => Promise<void>;
  setTrustedAutoConnect: (deviceId: string, enabled: boolean) => Promise<void>;
  revokeTrustedDevice: (deviceId: string) => Promise<void>;
  removeTrustedDevice: (deviceId: string) => Promise<void>;
  updateSettings: (patch: Partial<DesktopSettings>) => Promise<void>;
  setWebBridgeEnabled: (enabled: boolean) => Promise<void>;
  setWebBridgeSource: (source: WebAudioSource) => Promise<void>;
  setWebBridgeMuteLaptop: (muteLaptop: boolean) => Promise<void>;
  setWebBridgeRequireApproval: (require: boolean) => Promise<void>;
  setWebBridgeMaxListeners: (max: number) => Promise<void>;
  approveWebListener: (listenerId: number, approve: boolean) => Promise<void>;
  setWebBridgeIp: (ip: string | null) => Promise<void>;
  rotateWebBridgeQr: () => Promise<void>;
  kickWebListener: (listenerId: number) => Promise<void>;
  setWebBridgePaused: (paused: boolean) => Promise<void>;
  setWebBridgeAudioControls: (volume: number, muted: boolean) => Promise<void>;
}

const isTauriRuntime = () =>
  typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

export const useWaveLinkStore = create<WaveLinkStore>((set, get) => ({
  tab: "dashboard",
  overview: null,
  loading: true,
  error: null,

  setTab: (tab) => set({ tab }),
  clearError: () => set({ error: null }),

  init: async () => {
    await get().refreshOverview();

    const unlisteners: UnlistenFn[] = [];
    if (isTauriRuntime()) {
      unlisteners.push(
        await listen<AppOverviewSnapshot>("wavelink://state-updated", (event) => {
          applyThemeAndDir(event.payload.settings);
          set({ overview: event.payload, loading: false });
        })
      );
      unlisteners.push(
        await listen<string>("wavelink://error", (event) => {
          set({ error: event.payload });
        })
      );
    }

    const timer = window.setInterval(() => {
      void get().refreshOverview();
    }, 1500);

    return () => {
      window.clearInterval(timer);
      for (const un of unlisteners) {
        un();
      }
    };
  },

  refreshOverview: async () => {
    if (!isTauriRuntime()) {
      set({
        loading: false,
        error:
          "WaveLink Desktop UI must be launched inside the Tauri native runtime to access PipeWire and LAN services.",
      });
      return;
    }
    try {
      const overview = await invoke<AppOverviewSnapshot>("get_app_overview");
      applyThemeAndDir(overview.settings);
      set({ overview, loading: false });
    } catch (err) {
      set({ error: String(err), loading: false });
    }
  },

  refreshAudioDevices: async () => {
    try {
      await invoke("refresh_audio_devices");
      await get().refreshOverview();
    } catch (err) {
      set({ error: String(err) });
    }
  },

  startStreaming: async (mode, config) => {
    try {
      set({ error: null });
      await invoke("start_streaming", { mode, config });
      await get().refreshOverview();
    } catch (err) {
      set({ error: String(err) });
    }
  },

  stopStreaming: async () => {
    try {
      await invoke("stop_streaming");
      await get().refreshOverview();
    } catch (err) {
      set({ error: String(err) });
    }
  },

  setPaused: async (paused) => {
    try {
      await invoke("set_stream_paused", { paused });
      await get().refreshOverview();
    } catch (err) {
      set({ error: String(err) });
    }
  },

  setPrimaryAudioControls: async (volume, gainDb, muted) => {
    try {
      await invoke("set_primary_audio_controls", { volume, gainDb, muted });
      await get().refreshOverview();
    } catch (err) {
      set({ error: String(err) });
    }
  },

  setReverseAudioControls: async (volume, muted) => {
    try {
      await invoke("set_reverse_audio_controls", { volume, muted });
      await get().refreshOverview();
    } catch (err) {
      set({ error: String(err) });
    }
  },

  updateAudioConfig: async (config) => {
    try {
      await invoke("update_audio_config", { config });
      await get().refreshOverview();
    } catch (err) {
      set({ error: String(err) });
    }
  },

  disconnectSession: async () => {
    try {
      await invoke("disconnect_session");
      await get().refreshOverview();
    } catch (err) {
      set({ error: String(err) });
    }
  },

  respondToPairing: async (sessionIdHex, approve) => {
    try {
      await invoke("respond_to_pairing", { sessionIdHex, approve });
      await get().refreshOverview();
    } catch (err) {
      set({ error: String(err) });
    }
  },

  renameTrustedDevice: async (deviceId, alias) => {
    try {
      await invoke("rename_trusted_device", { deviceId, alias });
      await get().refreshOverview();
    } catch (err) {
      set({ error: String(err) });
    }
  },

  setTrustedAutoConnect: async (deviceId, enabled) => {
    try {
      await invoke("set_trusted_auto_connect", { deviceId, enabled });
      await get().refreshOverview();
    } catch (err) {
      set({ error: String(err) });
    }
  },

  revokeTrustedDevice: async (deviceId) => {
    try {
      await invoke("revoke_trusted_device", { deviceId });
      await get().refreshOverview();
    } catch (err) {
      set({ error: String(err) });
    }
  },

  removeTrustedDevice: async (deviceId) => {
    try {
      await invoke("remove_trusted_device", { deviceId });
      await get().refreshOverview();
    } catch (err) {
      set({ error: String(err) });
    }
  },

  updateSettings: async (patch) => {
    const current = get().overview?.settings;
    if (!current) return;
    const next: DesktopSettings = { ...current, ...patch };
    try {
      await invoke("update_settings", { settings: next });
      applyThemeAndDir(next);
      await get().refreshOverview();
    } catch (err) {
      set({ error: String(err) });
    }
  },

  setWebBridgeEnabled: async (enabled) => {
    try {
      await invoke("set_web_bridge_enabled", { enabled });
      await get().refreshOverview();
    } catch (err) {
      set({ error: String(err) });
    }
  },

  setWebBridgeSource: async (source) => {
    try {
      await invoke("set_web_bridge_source", { source });
      await get().refreshOverview();
    } catch (err) {
      set({ error: String(err) });
    }
  },

  setWebBridgeMuteLaptop: async (muteLaptop) => {
    try {
      await invoke("set_web_bridge_mute_laptop", { muteLaptop });
      await get().refreshOverview();
    } catch (err) {
      set({ error: String(err) });
    }
  },

  setWebBridgeRequireApproval: async (require) => {
    try {
      await invoke("set_web_bridge_require_approval", { require });
      await get().refreshOverview();
    } catch (err) {
      set({ error: String(err) });
    }
  },

  setWebBridgeMaxListeners: async (max) => {
    try {
      await invoke("set_web_bridge_max_listeners", { max });
      await get().refreshOverview();
    } catch (err) {
      set({ error: String(err) });
    }
  },

  approveWebListener: async (listenerId, approve) => {
    try {
      await invoke("approve_web_listener", { listenerId, approve });
      await get().refreshOverview();
    } catch (err) {
      set({ error: String(err) });
    }
  },

  setWebBridgeIp: async (ip) => {
    try {
      await invoke("set_web_bridge_ip", { ip });
      await get().refreshOverview();
    } catch (err) {
      set({ error: String(err) });
    }
  },

  rotateWebBridgeQr: async () => {
    try {
      await invoke("rotate_web_bridge_qr");
      await get().refreshOverview();
    } catch (err) {
      set({ error: String(err) });
    }
  },

  kickWebListener: async (listenerId) => {
    try {
      await invoke("kick_web_listener", { listenerId });
      await get().refreshOverview();
    } catch (err) {
      set({ error: String(err) });
    }
  },

  setWebBridgePaused: async (paused) => {
    try {
      await invoke("set_web_bridge_paused", { paused });
      await get().refreshOverview();
    } catch (err) {
      set({ error: String(err) });
    }
  },

  setWebBridgeAudioControls: async (volume, muted) => {
    try {
      await invoke("set_web_bridge_audio_controls", { volume, muted });
      await get().refreshOverview();
    } catch (err) {
      set({ error: String(err) });
    }
  },
}));

function applyThemeAndDir(settings: DesktopSettings) {
  const html = document.documentElement;
  if (settings.theme === "dark") {
    html.classList.add("dark");
  } else {
    html.classList.remove("dark");
  }
  html.dir = settings.language === "ar" ? "rtl" : "ltr";
  html.lang = settings.language;
}
