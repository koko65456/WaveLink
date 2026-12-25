import { Activity, Network } from "lucide-react";
import { useWaveLinkStore } from "../store/useWaveLinkStore";
import { translations } from "../i18n/translations";

function formatUptime(secs: number): string {
  const h = Math.floor(secs / 3600);
  const m = Math.floor((secs % 3600) / 60);
  const s = secs % 60;
  return `${String(h).padStart(2, "0")}:${String(m).padStart(2, "0")}:${String(s).padStart(2, "0")}`;
}

export function DiagnosticsPage() {
  const { overview } = useWaveLinkStore();
  if (!overview) return null;

  const t = translations[overview.settings.language].diagnostics;
  const m = overview.metrics;

  const cards = [
    { label: t.engineState, value: m.engine_state.toUpperCase() },
    { label: t.latency, value: m.latency_ms > 0 ? `${m.latency_ms.toFixed(2)} ms` : "0.00 ms" },
    { label: t.jitter, value: `${m.jitter_ms.toFixed(2)} ms` },
    { label: t.packetLoss, value: `${m.packet_loss_percent.toFixed(2)} %` },
    { label: t.bitrate, value: `${(m.current_bitrate_bps / 1000).toFixed(1)} kbps` },
    { label: t.bufferSize, value: `${m.buffer_size_ms} ms` },
    { label: t.underruns, value: String(m.audio_underruns) },
    { label: t.clipping, value: String(m.clipping_events) },
    { label: t.uptime, value: formatUptime(m.uptime_secs) },
  ];

  return (
    <div className="space-y-6">
      <div>
        <h1 className="flex items-center gap-2 text-xl font-semibold">
          <Activity className="h-5 w-5 text-wave-500" />
          {t.title}
        </h1>
        <p className="mt-1 text-sm text-zinc-500 dark:text-zinc-400">{t.subtitle}</p>
      </div>

      <div className="grid grid-cols-2 gap-4 md:grid-cols-3">
        {cards.map((c) => (
          <div
            key={c.label}
            className="rounded-2xl border border-zinc-200 bg-white p-4 dark:border-charcoal-700 dark:bg-charcoal-900"
          >
            <div className="text-xs text-zinc-500 dark:text-zinc-400">{c.label}</div>
            <div className="mt-2 font-mono text-xl font-semibold">{c.value}</div>
          </div>
        ))}
      </div>

      <section className="rounded-2xl border border-zinc-200 bg-white p-6 dark:border-charcoal-700 dark:bg-charcoal-900">
        <h2 className="flex items-center gap-2 text-base font-semibold">
          <Network className="h-5 w-5 text-wave-500" />
          {t.networkDetails}
        </h2>
        <div className="mt-4 grid grid-cols-1 gap-3 text-sm md:grid-cols-2">
          <div className="flex justify-between rounded-xl bg-zinc-50 px-4 py-3 dark:bg-charcoal-800/60">
            <span className="text-zinc-500">{t.localIp}</span>
            <span className="font-mono">{overview.network.diagnostic_ipv4 ?? "N/A"}</span>
          </div>
          <div className="flex justify-between rounded-xl bg-zinc-50 px-4 py-3 dark:bg-charcoal-800/60">
            <span className="text-zinc-500">{t.controlPort}</span>
            <span className="font-mono">{overview.control_port}</span>
          </div>
          <div className="flex justify-between rounded-xl bg-zinc-50 px-4 py-3 dark:bg-charcoal-800/60">
            <span className="text-zinc-500">{t.discoveryMode}</span>
            <span className="font-mono">
              {overview.mdns_active ? "mDNS + UDP Fallback" : "UDP Fallback"}
            </span>
          </div>
          <div className="flex justify-between rounded-xl bg-zinc-50 px-4 py-3 dark:bg-charcoal-800/60">
            <span className="text-zinc-500">{t.packets}</span>
            <span className="font-mono">
              {m.packets_sent} / {m.packets_received} / {m.packets_lost} / {m.plc_frames_generated}
            </span>
          </div>
        </div>
      </section>
    </div>
  );
}
