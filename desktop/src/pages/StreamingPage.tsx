import { useState, useEffect } from "react";
import { Play, Square, Volume2, VolumeX, Sliders } from "lucide-react";
import { useWaveLinkStore } from "../store/useWaveLinkStore";
import { translations } from "../i18n/translations";
import type { AudioConfig, LatencyPreset, StreamMode } from "../types/wavelink";

const MODES: StreamMode[] = [
  "desktop_to_android",
  "android_mic_to_desktop",
  "android_audio_to_desktop",
  "desktop_mic_to_android",
  "two_way",
];

const SAMPLE_RATES: AudioConfig["sample_rate"][] = [16000, 24000, 44100, 48000];
const BITRATES: AudioConfig["bitrate_bps"][] = [32000, 64000, 96000, 128000, 192000, 256000];
const PRESETS: LatencyPreset[] = ["low_latency", "balanced", "high_quality", "custom"];

export function StreamingPage() {
  const {
    overview,
    startStreaming,
    stopStreaming,
    updateAudioConfig,
    setPrimaryAudioControls,
    setReverseAudioControls,
    updateSettings,
  } = useWaveLinkStore();

  const [mode, setMode] = useState<StreamMode>("desktop_to_android");
  const [config, setConfig] = useState<AudioConfig | null>(null);

  useEffect(() => {
    if (overview && !config) {
      setMode(overview.settings.preferred_mode);
      setConfig(overview.settings.audio_config);
    }
  }, [overview, config]);

  if (!overview || !config) return null;

  const t = translations[overview.settings.language];
  const session = overview.active_session;
  const volume = session?.volume ?? 1.0;
  const gainDb = session?.gain_db ?? 0.0;
  const muted = session?.muted ?? false;
  const revVol = session?.reverse_volume ?? 1.0;
  const revMuted = session?.reverse_muted ?? false;

  const handlePresetChange = (preset: LatencyPreset) => {
    setConfig({
      ...config,
      preset,
      frame_duration_ms: preset === "low_latency" ? 10 : 20,
      custom_buffer_ms: preset === "custom" ? config.custom_buffer_ms ?? 50 : null,
    });
  };

  return (
    <div className="space-y-6">
      <div className="flex flex-wrap items-center justify-between gap-4">
        <h1 className="text-xl font-semibold">{t.streaming.title}</h1>
        <div className="flex items-center gap-2">
          {session?.streaming ? (
            <button
              onClick={() => void stopStreaming()}
              className="inline-flex items-center gap-2 rounded-xl bg-rose-600 px-4 py-2 text-sm font-medium text-white hover:bg-rose-500"
            >
              <Square className="h-4 w-4" />
              {t.dashboard.stopStream}
            </button>
          ) : (
            <button
              onClick={() => void startStreaming(mode, config)}
              disabled={!session}
              className="inline-flex items-center gap-2 rounded-xl bg-wave-600 px-4 py-2 text-sm font-medium text-white hover:bg-wave-500 disabled:cursor-not-allowed disabled:opacity-40"
            >
              <Play className="h-4 w-4" />
              {t.dashboard.startStream}
            </button>
          )}
        </div>
      </div>

      {/* Mode Selector */}
      <section className="rounded-2xl border border-zinc-200 bg-white p-6 dark:border-charcoal-700 dark:bg-charcoal-900">
        <h2 className="text-sm font-semibold">{t.streaming.mode}</h2>
        <div className="mt-3 grid grid-cols-1 gap-2.5 md:grid-cols-2 lg:grid-cols-3">
          {MODES.map((m) => (
            <button
              key={m}
              onClick={() => {
                setMode(m);
                void updateSettings({ preferred_mode: m });
              }}
              className={`rounded-xl border px-4 py-3 text-start text-sm font-medium transition-colors ${
                mode === m
                  ? "border-wave-500 bg-wave-500/15 text-wave-600 dark:text-wave-300"
                  : "border-zinc-200 hover:bg-zinc-50 dark:border-charcoal-700 dark:hover:bg-charcoal-800"
              }`}
            >
              {t.modes[m]}
            </button>
          ))}
        </div>
      </section>

      {/* Format & Quality */}
      <section className="rounded-2xl border border-zinc-200 bg-white p-6 dark:border-charcoal-700 dark:bg-charcoal-900">
        <div className="grid grid-cols-1 gap-6 md:grid-cols-2">
          <div>
            <label className="text-xs font-medium text-zinc-500 dark:text-zinc-400">
              {t.streaming.preset}
            </label>
            <div className="mt-2 grid grid-cols-2 gap-2">
              {PRESETS.map((p) => (
                <button
                  key={p}
                  onClick={() => handlePresetChange(p)}
                  className={`rounded-xl border px-3 py-2 text-xs font-medium ${
                    config.preset === p
                      ? "border-wave-500 bg-wave-500/15 text-wave-500"
                      : "border-zinc-200 dark:border-charcoal-700"
                  }`}
                >
                  {t.streaming[p]}
                </button>
              ))}
            </div>
            {config.preset === "custom" && (
              <div className="mt-3">
                <div className="flex justify-between text-xs text-zinc-400">
                  <span>{t.streaming.customBuffer}</span>
                  <span className="font-mono">{config.custom_buffer_ms ?? 50} ms</span>
                </div>
                <input
                  type="range"
                  min={10}
                  max={300}
                  step={5}
                  value={config.custom_buffer_ms ?? 50}
                  onChange={(e) =>
                    setConfig({
                      ...config,
                      custom_buffer_ms: parseInt(e.target.value, 10),
                    })
                  }
                  className="mt-1 w-full"
                />
              </div>
            )}
          </div>

          <div className="space-y-4">
            <div>
              <label className="text-xs font-medium text-zinc-500 dark:text-zinc-400">
                {t.streaming.sampleRate}
              </label>
              <div className="mt-2 grid grid-cols-4 gap-2">
                {SAMPLE_RATES.map((sr) => (
                  <button
                    key={sr}
                    onClick={() => setConfig({ ...config, sample_rate: sr })}
                    className={`rounded-xl border py-2 font-mono text-xs ${
                      config.sample_rate === sr
                        ? "border-wave-500 bg-wave-500/15 text-wave-500"
                        : "border-zinc-200 dark:border-charcoal-700"
                    }`}
                  >
                    {sr / 1000}k
                  </button>
                ))}
              </div>
            </div>

            <div>
              <label className="text-xs font-medium text-zinc-500 dark:text-zinc-400">
                {t.streaming.channels}
              </label>
              <div className="mt-2 grid grid-cols-2 gap-2">
                <button
                  onClick={() => setConfig({ ...config, channels: 1 })}
                  className={`rounded-xl border py-2 text-xs font-medium ${
                    config.channels === 1
                      ? "border-wave-500 bg-wave-500/15 text-wave-500"
                      : "border-zinc-200 dark:border-charcoal-700"
                  }`}
                >
                  {t.streaming.mono}
                </button>
                <button
                  onClick={() => setConfig({ ...config, channels: 2 })}
                  className={`rounded-xl border py-2 text-xs font-medium ${
                    config.channels === 2
                      ? "border-wave-500 bg-wave-500/15 text-wave-500"
                      : "border-zinc-200 dark:border-charcoal-700"
                  }`}
                >
                  {t.streaming.stereo}
                </button>
              </div>
            </div>
          </div>
        </div>

        <div className="mt-6">
          <label className="text-xs font-medium text-zinc-500 dark:text-zinc-400">
            {t.streaming.bitrate}
          </label>
          <div className="mt-2 grid grid-cols-3 gap-2 md:grid-cols-6">
            {BITRATES.map((br) => (
              <button
                key={br}
                onClick={() => setConfig({ ...config, bitrate_bps: br })}
                className={`rounded-xl border py-2 font-mono text-xs ${
                  config.bitrate_bps === br
                    ? "border-wave-500 bg-wave-500/15 text-wave-500"
                    : "border-zinc-200 dark:border-charcoal-700"
                }`}
              >
                {br / 1000} kbps
              </button>
            ))}
          </div>

          <div className="mt-4 flex flex-wrap items-center justify-between gap-4">
            <label className="flex items-center gap-2.5 text-sm">
              <input
                type="checkbox"
                checked={config.auto_bitrate}
                onChange={(e) => setConfig({ ...config, auto_bitrate: e.target.checked })}
                className="h-4 w-4 rounded accent-wave-600"
              />
              {t.streaming.autoBitrate}
            </label>

            <button
              onClick={() => void updateAudioConfig(config)}
              className="inline-flex items-center gap-2 rounded-xl bg-wave-600 px-4 py-2 text-sm font-medium text-white hover:bg-wave-500"
            >
              <Sliders className="h-4 w-4" />
              {t.streaming.applyConfig}
            </button>
          </div>
        </div>
      </section>

      {/* Volume, Gain, and Two-Way Independent Direction Controls */}
      <section className="rounded-2xl border border-zinc-200 bg-white p-6 dark:border-charcoal-700 dark:bg-charcoal-900">
        <div className="grid grid-cols-1 gap-6 md:grid-cols-2">
          <div className="space-y-4">
            <div className="flex items-center gap-3">
              <button
                onClick={() => void setPrimaryAudioControls(volume, gainDb, !muted)}
                className="flex h-10 w-10 items-center justify-center rounded-xl border border-zinc-300 dark:border-charcoal-600"
              >
                {muted ? (
                  <VolumeX className="h-5 w-5 text-rose-500" />
                ) : (
                  <Volume2 className="h-5 w-5 text-wave-500" />
                )}
              </button>
              <div className="flex-1">
                <div className="flex justify-between text-xs text-zinc-400">
                  <span>{t.streaming.volume}</span>
                  <span className="font-mono">{Math.round(volume * 100)}%</span>
                </div>
                <input
                  type="range"
                  min={0}
                  max={2}
                  step={0.05}
                  value={volume}
                  onChange={(e) =>
                    void setPrimaryAudioControls(parseFloat(e.target.value), gainDb, muted)
                  }
                  className="mt-1 w-full"
                />
              </div>
            </div>

            <div>
              <div className="flex justify-between text-xs text-zinc-400">
                <span>{t.streaming.gain}</span>
                <span className="font-mono">
                  {gainDb >= 0 ? `+${gainDb.toFixed(1)}` : gainDb.toFixed(1)} dB
                </span>
              </div>
              <input
                type="range"
                min={-12}
                max={12}
                step={0.5}
                value={gainDb}
                onChange={(e) =>
                  void setPrimaryAudioControls(volume, parseFloat(e.target.value), muted)
                }
                className="mt-1 w-full"
              />
            </div>
          </div>

          <div className="flex items-center gap-3">
            <button
              onClick={() => void setReverseAudioControls(revVol, !revMuted)}
              className="flex h-10 w-10 items-center justify-center rounded-xl border border-zinc-300 dark:border-charcoal-600"
            >
              {revMuted ? (
                <VolumeX className="h-5 w-5 text-rose-500" />
              ) : (
                <Volume2 className="h-5 w-5 text-wave-500" />
              )}
            </button>
            <div className="flex-1">
              <div className="flex justify-between text-xs text-zinc-400">
                <span>{t.streaming.reverseVolume}</span>
                <span className="font-mono">{Math.round(revVol * 100)}%</span>
              </div>
              <input
                type="range"
                min={0}
                max={2}
                step={0.05}
                value={revVol}
                onChange={(e) =>
                  void setReverseAudioControls(parseFloat(e.target.value), revMuted)
                }
                className="mt-1 w-full"
              />
            </div>
          </div>
        </div>
      </section>
    </div>
  );
}
