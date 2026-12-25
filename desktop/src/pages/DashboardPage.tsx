import {
  Laptop,
  Smartphone,
  Wifi,
  WifiOff,
  Play,
  Square,
  Pause,
  Volume2,
  VolumeX,
  Unplug,
  Radio,
  AlertTriangle,
} from "lucide-react";
import { useWaveLinkStore } from "../store/useWaveLinkStore";
import { translations } from "../i18n/translations";
import { AudioLevelMeter } from "../components/AudioLevelMeter";

export function DashboardPage() {
  const {
    overview,
    startStreaming,
    stopStreaming,
    setPaused,
    setPrimaryAudioControls,
    disconnectSession,
  } = useWaveLinkStore();

  if (!overview) return null;
  const lang = overview.settings.language;
  const t = translations[lang];
  const session = overview.active_session;
  const isStreaming = Boolean(session?.streaming);

  return (
    <div className="space-y-6">
      {/* Network warnings if any */}
      {overview.network.warnings.length > 0 && (
        <div className="rounded-2xl border border-amber-500/30 bg-amber-500/10 p-4 text-sm text-amber-800 dark:text-amber-300">
          <div className="flex items-start gap-3">
            <AlertTriangle className="mt-0.5 h-5 w-5 shrink-0" />
            <div className="space-y-1">
              {overview.network.warnings.map((w, idx) => (
                <p key={idx}>{w}</p>
              ))}
            </div>
          </div>
        </div>
      )}

      {/* Top status summary cards */}
      <div className="grid grid-cols-1 gap-4 md:grid-cols-3">
        <div className="rounded-2xl border border-zinc-200 bg-white p-5 dark:border-charcoal-700 dark:bg-charcoal-900">
          <div className="text-xs font-medium text-zinc-500 dark:text-zinc-400">
            {t.dashboard.activeSession}
          </div>
          <div className="mt-2 flex items-center gap-2 text-lg font-semibold">
            <span
              className={`h-2.5 w-2.5 rounded-full ${
                isStreaming
                  ? "bg-emerald-500 animate-pulse"
                  : session
                  ? "bg-wave-500"
                  : "bg-zinc-400"
              }`}
            />
            {isStreaming
              ? session?.paused
                ? t.status.paused
                : t.status.streaming
              : session
              ? t.status.connected
              : t.status.ready}
          </div>
          <div className="mt-1 text-xs text-zinc-500 dark:text-zinc-400">
            {overview.device_name}
          </div>
        </div>

        <div className="rounded-2xl border border-zinc-200 bg-white p-5 dark:border-charcoal-700 dark:bg-charcoal-900">
          <div className="text-xs font-medium text-zinc-500 dark:text-zinc-400">
            {t.diagnostics.discoveryMode}
          </div>
          <div className="mt-2 flex items-center gap-2 text-lg font-semibold">
            {overview.network.connected ? (
              <Wifi className="h-5 w-5 text-wave-500" />
            ) : (
              <WifiOff className="h-5 w-5 text-rose-500" />
            )}
            <span>
              {overview.network.connected
                ? overview.network.primary_kind.toUpperCase()
                : t.status.offline}
            </span>
          </div>
          <div className="mt-1 flex items-center gap-2 text-xs text-zinc-500 dark:text-zinc-400">
            <span>{overview.mdns_active ? t.status.mdnsActive : t.status.udpFallback}</span>
            <span>•</span>
            <span>{overview.audio_devices.backend}</span>
          </div>
        </div>

        <div className="rounded-2xl border border-zinc-200 bg-white p-5 dark:border-charcoal-700 dark:bg-charcoal-900">
          <div className="text-xs font-medium text-zinc-500 dark:text-zinc-400">
            {t.dashboard.audioActivity}
          </div>
          <div className="mt-3 space-y-2.5">
            <AudioLevelMeter
              label={t.dashboard.inputLevel}
              rms={overview.metrics.input_level_rms}
              active={isStreaming}
            />
            <AudioLevelMeter
              label={t.dashboard.outputLevel}
              rms={overview.metrics.output_level_rms}
              active={isStreaming}
            />
          </div>
        </div>
      </div>

      {/* Active Session Card */}
      <div className="rounded-2xl border border-zinc-200 bg-white p-6 dark:border-charcoal-700 dark:bg-charcoal-900">
        <div className="flex flex-wrap items-center justify-between gap-4">
          <div>
            <h2 className="text-base font-semibold">{t.dashboard.activeSession}</h2>
            {session ? (
              <p className="mt-1 text-sm text-zinc-500 dark:text-zinc-400">
                {session.peer_name} •{" "}
                {session.mode ? t.modes[session.mode] : t.status.connected}
              </p>
            ) : (
              <p className="mt-1 text-sm text-zinc-500 dark:text-zinc-400">
                {t.dashboard.noActiveSessionHint}
              </p>
            )}
          </div>

          {session && (
            <div className="flex flex-wrap items-center gap-2">
              {!session.streaming ? (
                <button
                  onClick={() =>
                    void startStreaming(
                      overview.settings.preferred_mode,
                      overview.settings.audio_config
                    )
                  }
                  className="inline-flex items-center gap-2 rounded-xl bg-wave-600 px-4 py-2 text-sm font-medium text-white hover:bg-wave-500"
                >
                  <Play className="h-4 w-4" />
                  {t.dashboard.startStream}
                </button>
              ) : (
                <>
                  <button
                    onClick={() => void setPaused(!session.paused)}
                    className="inline-flex items-center gap-2 rounded-xl border border-zinc-300 px-3.5 py-2 text-sm font-medium hover:bg-zinc-100 dark:border-charcoal-600 dark:hover:bg-charcoal-800"
                  >
                    <Pause className="h-4 w-4" />
                    {session.paused ? t.dashboard.resume : t.dashboard.pause}
                  </button>
                  <button
                    onClick={() => void stopStreaming()}
                    className="inline-flex items-center gap-2 rounded-xl bg-amber-600 px-4 py-2 text-sm font-medium text-white hover:bg-amber-500"
                  >
                    <Square className="h-4 w-4" />
                    {t.dashboard.stopStream}
                  </button>
                </>
              )}
              <button
                onClick={() => void disconnectSession()}
                className="inline-flex items-center gap-2 rounded-xl border border-rose-500/40 bg-rose-500/10 px-3.5 py-2 text-sm font-medium text-rose-600 hover:bg-rose-500/20 dark:text-rose-400"
              >
                <Unplug className="h-4 w-4" />
                {t.dashboard.disconnect}
              </button>
            </div>
          )}
        </div>

        {session && (
          <div className="mt-5 grid grid-cols-1 gap-4 border-t border-zinc-200 pt-5 dark:border-charcoal-700 md:grid-cols-2">
            <div className="flex items-center gap-3">
              <button
                onClick={() =>
                  void setPrimaryAudioControls(
                    session.volume,
                    session.gain_db,
                    !session.muted
                  )
                }
                className="flex h-10 w-10 items-center justify-center rounded-xl border border-zinc-300 hover:bg-zinc-100 dark:border-charcoal-600 dark:hover:bg-charcoal-800"
                title={session.muted ? t.dashboard.unmute : t.dashboard.mute}
              >
                {session.muted ? (
                  <VolumeX className="h-5 w-5 text-rose-500" />
                ) : (
                  <Volume2 className="h-5 w-5 text-wave-500" />
                )}
              </button>
              <div className="flex-1">
                <div className="flex justify-between text-xs text-zinc-500 dark:text-zinc-400">
                  <span>{t.streaming.volume}</span>
                  <span className="font-mono">{Math.round(session.volume * 100)}%</span>
                </div>
                <input
                  type="range"
                  min={0}
                  max={2}
                  step={0.05}
                  value={session.volume}
                  onChange={(e) =>
                    void setPrimaryAudioControls(
                      parseFloat(e.target.value),
                      session.gain_db,
                      session.muted
                    )
                  }
                  className="mt-1 w-full"
                />
              </div>
            </div>

            <div className="flex flex-wrap items-center justify-end gap-4 text-xs text-zinc-500 dark:text-zinc-400">
              <span>
                {session.audio_config.sample_rate / 1000} kHz •{" "}
                {session.audio_config.channels === 2 ? t.streaming.stereo : t.streaming.mono}
              </span>
              <span>{Math.round(session.audio_config.bitrate_bps / 1000)} kbps</span>
              <span className="font-mono">
                {overview.metrics.latency_ms > 0
                  ? `${overview.metrics.latency_ms.toFixed(1)} ms`
                  : "—"}
              </span>
            </div>
          </div>
        )}
      </div>

      {/* Discovered Nearby Devices */}
      <div className="rounded-2xl border border-zinc-200 bg-white p-6 dark:border-charcoal-700 dark:bg-charcoal-900">
        <div className="flex items-center justify-between">
          <div className="flex items-center gap-2.5">
            <h2 className="text-base font-semibold">{t.dashboard.discoveredDevices}</h2>
            <span className="inline-flex items-center gap-1.5 rounded-full bg-wave-500/15 px-2.5 py-0.5 text-xs font-medium text-wave-600 dark:text-wave-400">
              <Radio className="h-3.5 w-3.5 animate-pulse" />
              {t.status.scanning}
            </span>
          </div>
          <span className="text-xs text-zinc-500 dark:text-zinc-400">
            {overview.discovered_devices.length}
          </span>
        </div>

        {overview.discovered_devices.length === 0 ? (
          <div className="mt-6 rounded-xl border border-dashed border-zinc-300 p-8 text-center dark:border-charcoal-700">
            <p className="text-sm font-medium text-zinc-600 dark:text-zinc-300">
              {t.dashboard.noDevicesFound}
            </p>
            <p className="mt-1 text-xs text-zinc-500 dark:text-zinc-400">
              {t.dashboard.noDevicesHint}
            </p>
          </div>
        ) : (
          <div className="mt-4 grid grid-cols-1 gap-3 md:grid-cols-2">
            {overview.discovered_devices.map((dev) => {
              const isConnected = session?.peer_device_id === dev.device_id;
              return (
                <div
                  key={dev.device_id}
                  className="flex items-center justify-between rounded-xl border border-zinc-200 p-4 dark:border-charcoal-700 dark:bg-charcoal-800/60"
                >
                  <div className="flex items-center gap-3">
                    <div className="flex h-10 w-10 items-center justify-center rounded-xl bg-wave-500/15 text-wave-500">
                      {dev.platform === "android" ? (
                        <Smartphone className="h-5 w-5" />
                      ) : (
                        <Laptop className="h-5 w-5" />
                      )}
                    </div>
                    <div>
                      <div className="font-medium">{dev.device_name}</div>
                      <div className="text-xs text-zinc-500 dark:text-zinc-400">
                        {dev.platform.toUpperCase()} • v{dev.app_version} •{" "}
                        {dev.discovered_via === "mdns" ? "mDNS" : "UDP"}
                      </div>
                    </div>
                  </div>
                  <span
                    className={`rounded-full px-2.5 py-1 text-xs font-medium ${
                      isConnected
                        ? "bg-emerald-500/15 text-emerald-500"
                        : dev.availability === "busy"
                        ? "bg-amber-500/15 text-amber-500"
                        : "bg-wave-500/15 text-wave-500"
                    }`}
                  >
                    {isConnected
                      ? t.status.connected
                      : dev.availability === "busy"
                      ? t.status.busy
                      : t.status.available}
                  </span>
                </div>
              );
            })}
          </div>
        )}
      </div>
    </div>
  );
}
