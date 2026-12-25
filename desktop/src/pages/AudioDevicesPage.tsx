import { RefreshCw, Speaker, Mic, CheckCircle2 } from "lucide-react";
import { useWaveLinkStore } from "../store/useWaveLinkStore";
import { translations } from "../i18n/translations";

export function AudioDevicesPage() {
  const { overview, refreshAudioDevices, updateSettings } = useWaveLinkStore();
  if (!overview) return null;

  const t = translations[overview.settings.language].audioDevices;
  const snap = overview.audio_devices;

  return (
    <div className="space-y-6">
      <div className="flex flex-wrap items-center justify-between gap-4">
        <div>
          <h1 className="text-xl font-semibold">{t.title}</h1>
          <p className="text-sm text-zinc-500 dark:text-zinc-400">
            {t.backend}: <span className="font-medium text-wave-500">{snap.backend}</span>
          </p>
        </div>
        <button
          onClick={() => void refreshAudioDevices()}
          className="inline-flex items-center gap-2 rounded-xl border border-zinc-300 px-4 py-2 text-sm font-medium hover:bg-zinc-100 dark:border-charcoal-600 dark:hover:bg-charcoal-800"
        >
          <RefreshCw className="h-4 w-4" />
          {t.refresh}
        </button>
      </div>

      {!snap.available && snap.error_message && (
        <div className="rounded-2xl border border-rose-500/40 bg-rose-500/10 p-4 text-sm text-rose-500">
          {snap.error_message}
        </div>
      )}

      {/* System Outputs (also used as PipeWire System Audio capture targets) */}
      <section className="rounded-2xl border border-zinc-200 bg-white p-6 dark:border-charcoal-700 dark:bg-charcoal-900">
        <div className="flex items-center justify-between">
          <h2 className="flex items-center gap-2 text-base font-semibold">
            <Speaker className="h-5 w-5 text-wave-500" />
            {t.outputs}
          </h2>
          <button
            onClick={() =>
              void updateSettings({
                selected_capture_device: null,
                selected_playback_device: null,
              })
            }
            className="text-xs font-medium text-wave-500 hover:underline"
          >
            {t.followDefault}
          </button>
        </div>

        <div className="mt-4 space-y-2.5">
          {snap.outputs.map((dev) => {
            const isCapture = overview.settings.selected_capture_device === dev.name;
            const isPlayback = overview.settings.selected_playback_device === dev.name;
            return (
              <div
                key={dev.id}
                className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-zinc-200 p-4 dark:border-charcoal-700 dark:bg-charcoal-800/50"
              >
                <div>
                  <div className="flex flex-wrap items-center gap-2 font-medium">
                    <span>{dev.description}</span>
                    {dev.is_default && (
                      <span className="rounded-full bg-emerald-500/15 px-2 py-0.5 text-[11px] text-emerald-500">
                        {t.defaultBadge}
                      </span>
                    )}
                    {dev.is_virtual && (
                      <span className="rounded-full bg-zinc-500/15 px-2 py-0.5 text-[11px] text-zinc-400">
                        {t.virtualBadge}
                      </span>
                    )}
                    {dev.is_wavelink_device && (
                      <span className="rounded-full bg-wave-500/20 px-2 py-0.5 text-[11px] text-wave-400">
                        {t.wavelinkBadge}
                      </span>
                    )}
                  </div>
                  <div className="mt-0.5 font-mono text-xs text-zinc-500">{dev.name}</div>
                </div>
                <div className="flex items-center gap-2">
                  <button
                    onClick={() =>
                      void updateSettings({
                        selected_capture_device: isCapture ? null : dev.name,
                      })
                    }
                    className={`inline-flex items-center gap-1.5 rounded-lg px-3 py-1.5 text-xs font-medium ${
                      isCapture
                        ? "bg-wave-600 text-white"
                        : "border border-zinc-300 hover:bg-zinc-100 dark:border-charcoal-600 dark:hover:bg-charcoal-700"
                    }`}
                  >
                    {isCapture && <CheckCircle2 className="h-3.5 w-3.5" />}
                    {t.useForCapture}
                  </button>
                  <button
                    onClick={() =>
                      void updateSettings({
                        selected_playback_device: isPlayback ? null : dev.name,
                      })
                    }
                    className={`inline-flex items-center gap-1.5 rounded-lg px-3 py-1.5 text-xs font-medium ${
                      isPlayback
                        ? "bg-wave-600 text-white"
                        : "border border-zinc-300 hover:bg-zinc-100 dark:border-charcoal-600 dark:hover:bg-charcoal-700"
                    }`}
                  >
                    {isPlayback && <CheckCircle2 className="h-3.5 w-3.5" />}
                    {t.useForPlayback}
                  </button>
                </div>
              </div>
            );
          })}
        </div>
      </section>

      {/* Microphones & Virtual Sources (including WaveLink Virtual Microphone when active) */}
      <section className="rounded-2xl border border-zinc-200 bg-white p-6 dark:border-charcoal-700 dark:bg-charcoal-900">
        <h2 className="flex items-center gap-2 text-base font-semibold">
          <Mic className="h-5 w-5 text-wave-500" />
          {t.inputs}
        </h2>
        <div className="mt-4 space-y-2.5">
          {snap.inputs.map((dev) => {
            const isCapture = overview.settings.selected_capture_device === dev.name;
            return (
              <div
                key={dev.id}
                className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-zinc-200 p-4 dark:border-charcoal-700 dark:bg-charcoal-800/50"
              >
                <div>
                  <div className="flex flex-wrap items-center gap-2 font-medium">
                    <span>{dev.description}</span>
                    {dev.is_default && (
                      <span className="rounded-full bg-emerald-500/15 px-2 py-0.5 text-[11px] text-emerald-500">
                        {t.defaultBadge}
                      </span>
                    )}
                    {dev.is_virtual && (
                      <span className="rounded-full bg-zinc-500/15 px-2 py-0.5 text-[11px] text-zinc-400">
                        {t.virtualBadge}
                      </span>
                    )}
                    {dev.is_wavelink_device && (
                      <span className="rounded-full bg-wave-500/20 px-2 py-0.5 text-[11px] text-wave-400">
                        {t.wavelinkBadge}
                      </span>
                    )}
                  </div>
                  <div className="mt-0.5 font-mono text-xs text-zinc-500">{dev.name}</div>
                </div>
                <button
                  onClick={() =>
                    void updateSettings({
                      selected_capture_device: isCapture ? null : dev.name,
                    })
                  }
                  className={`inline-flex items-center gap-1.5 rounded-lg px-3 py-1.5 text-xs font-medium ${
                    isCapture
                      ? "bg-wave-600 text-white"
                      : "border border-zinc-300 hover:bg-zinc-100 dark:border-charcoal-600 dark:hover:bg-charcoal-700"
                  }`}
                >
                  {isCapture && <CheckCircle2 className="h-3.5 w-3.5" />}
                  {t.useForCapture}
                </button>
              </div>
            );
          })}
        </div>
      </section>
    </div>
  );
}
