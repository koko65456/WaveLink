import { memo, useState } from "react";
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
  QrCode,
  RefreshCw,
  Copy,
  Check,
  Mic,
  Speaker,
  Power,
  X,
  ShieldCheck,
  Headphones,
} from "lucide-react";
import { useWaveLinkStore } from "../store/useWaveLinkStore";
import { translations } from "../i18n/translations";
import { AudioLevelMeter } from "../components/AudioLevelMeter";

const MemoQrSvg = memo(function MemoQrSvg({ svg }: { svg: string }) {
  return (
    <div
      className="h-[212px] w-[212px] overflow-hidden rounded-xl bg-white p-2 shadow-sm [&>svg]:h-full [&>svg]:w-full"
      dangerouslySetInnerHTML={{ __html: svg }}
    />
  );
});

export function DashboardPage() {
  const {
    overview,
    startStreaming,
    stopStreaming,
    setPaused,
    setPrimaryAudioControls,
    disconnectSession,
    setWebBridgeEnabled,
    setWebBridgeSource,
    setWebBridgeMuteLaptop,
    setWebBridgeRequireApproval,
    setWebBridgeMaxListeners,
    approveWebListener,
    setWebBridgeIp,
    rotateWebBridgeQr,
    kickWebListener,
    setWebBridgePaused,
    setWebBridgeAudioControls,
  } = useWaveLinkStore();

  const [copied, setCopied] = useState(false);

  if (!overview) return null;
  const lang = overview.settings.language;
  const t = translations[lang];
  const session = overview.active_session;
  const wb = overview.web_bridge;
  const activeWebListeners = wb.listeners.filter((l) => l.listening).length;
  const isStreaming = Boolean(session?.streaming) || wb.streaming;

  const copyQrLink = async () => {
    if (!wb.primary_url) return;
    try {
      await navigator.clipboard.writeText(wb.primary_url);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1800);
    } catch {
      // Clipboard may be restricted in some environments
    }
  };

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

      {/* PRIMARY HERO: Instant Phone Audio via QR Code (No App Needed — Android & iPhone) */}
      <div className="rounded-2xl border border-wave-500/40 bg-gradient-to-br from-wave-600/10 via-white to-white p-6 shadow-sm dark:from-wave-600/15 dark:via-charcoal-900 dark:to-charcoal-900">
        <div className="flex flex-wrap items-start justify-between gap-3">
          <div>
            <div className="flex flex-wrap items-center gap-2">
              <div className="inline-flex items-center gap-1.5 rounded-full bg-wave-500/15 px-3 py-1 text-xs font-semibold text-wave-600 dark:text-wave-400">
                <QrCode className="h-3.5 w-3.5" />
                {t.qrDirect.badge}
              </div>
              <div className="inline-flex items-center gap-1.5 rounded-full bg-emerald-500/15 px-2.5 py-1 text-xs font-semibold text-emerald-600 dark:text-emerald-400">
                <ShieldCheck className="h-3.5 w-3.5" />
                {t.qrDirect.e2eeActive}
              </div>
            </div>
            <h2 className="mt-2.5 text-xl font-bold tracking-tight">
              {t.qrDirect.title}
            </h2>
            <p className="mt-1 max-w-2xl text-sm text-zinc-600 dark:text-zinc-400">
              {t.qrDirect.subtitle}
            </p>
          </div>

          <div className="flex items-center gap-2">
            <span
              className={`inline-flex items-center gap-1.5 rounded-full px-3 py-1 text-xs font-semibold ${
                !wb.enabled
                  ? "bg-zinc-500/15 text-zinc-500"
                  : wb.streaming && !wb.paused
                  ? "bg-emerald-500/15 text-emerald-500"
                  : wb.paused
                  ? "bg-amber-500/15 text-amber-500"
                  : "bg-wave-500/15 text-wave-500"
              }`}
            >
              <span
                className={`h-2 w-2 rounded-full ${
                  !wb.enabled
                    ? "bg-zinc-400"
                    : wb.streaming && !wb.paused
                    ? "bg-emerald-500"
                    : wb.paused
                    ? "bg-amber-500"
                    : "bg-wave-500"
                }`}
              />
              {!wb.enabled
                ? t.qrDirect.disabled
                : wb.streaming && !wb.paused
                ? `${activeWebListeners} • ${t.qrDirect.listeningNow}`
                : wb.paused
                ? t.status.paused
                : t.qrDirect.readyToScan}
            </span>

            <button
              onClick={() => void setWebBridgeEnabled(!wb.enabled)}
              className={`inline-flex items-center gap-1.5 rounded-xl border px-3 py-1.5 text-xs font-medium transition ${
                wb.enabled
                  ? "border-zinc-300 hover:bg-zinc-100 dark:border-charcoal-600 dark:hover:bg-charcoal-800"
                  : "border-wave-500 bg-wave-600 text-white hover:bg-wave-500"
              }`}
            >
              <Power className="h-3.5 w-3.5" />
              {wb.enabled ? t.qrDirect.disable : t.qrDirect.enable}
            </button>
          </div>
        </div>

        <div className="mt-5 grid grid-cols-1 gap-6 lg:grid-cols-[248px_1fr]">
          {/* QR Code Panel */}
          <div className="flex flex-col items-center justify-center rounded-2xl border border-zinc-200 bg-zinc-50 p-4 dark:border-charcoal-700 dark:bg-charcoal-950/70">
            {wb.enabled && wb.qr_svg ? (
              <>
                <MemoQrSvg svg={wb.qr_svg} />
                {wb.display_url && (
                  <div className="mt-3 w-full truncate text-center font-mono text-xs text-zinc-500 dark:text-zinc-400">
                    {wb.display_url}
                  </div>
                )}
              </>
            ) : (
              <div className="flex h-[212px] w-[212px] flex-col items-center justify-center rounded-xl border border-dashed border-zinc-300 p-4 text-center text-xs text-zinc-500 dark:border-charcoal-700 dark:text-zinc-400">
                <QrCode className="mb-2 h-8 w-8 opacity-40" />
                {wb.enabled ? t.qrDirect.noNetwork : t.qrDirect.disabled}
              </div>
            )}
          </div>

          {/* Controls, Source, Backup Code & Connected Phones */}
          <div className="flex flex-col justify-between gap-4">
            {/* Source selection + Quick actions */}
            <div className="space-y-4">
              <div className="flex flex-wrap items-center justify-between gap-3">
                <div>
                  <div className="text-xs font-medium text-zinc-500 dark:text-zinc-400">
                    {t.qrDirect.sourceLabel}
                  </div>
                  <div className="mt-1.5 inline-flex rounded-xl border border-zinc-200 bg-zinc-100 p-1 dark:border-charcoal-700 dark:bg-charcoal-800">
                    <button
                      onClick={() => void setWebBridgeSource("system_audio")}
                      className={`inline-flex items-center gap-1.5 rounded-lg px-3 py-1.5 text-xs font-semibold transition ${
                        wb.source === "system_audio"
                          ? "bg-wave-600 text-white shadow-sm"
                          : "text-zinc-600 hover:text-zinc-900 dark:text-zinc-300 dark:hover:text-white"
                      }`}
                    >
                      <Speaker className="h-3.5 w-3.5" />
                      {t.qrDirect.systemAudio}
                    </button>
                    <button
                      onClick={() => void setWebBridgeSource("desktop_mic")}
                      className={`inline-flex items-center gap-1.5 rounded-lg px-3 py-1.5 text-xs font-semibold transition ${
                        wb.source === "desktop_mic"
                          ? "bg-wave-600 text-white shadow-sm"
                          : "text-zinc-600 hover:text-zinc-900 dark:text-zinc-300 dark:hover:text-white"
                      }`}
                    >
                      <Mic className="h-3.5 w-3.5" />
                      {t.qrDirect.desktopMic}
                    </button>
                  </div>
                </div>

                {/* 6-Digit Backup Access Code + Security Actions */}
                <div className="flex flex-wrap items-center gap-2">
                  <div className="rounded-xl border border-zinc-200 bg-zinc-50 px-3 py-1.5 dark:border-charcoal-700 dark:bg-charcoal-800/80">
                    <div className="text-[10px] font-medium uppercase tracking-wide text-zinc-500 dark:text-zinc-400">
                      {t.qrDirect.accessCode}
                    </div>
                    <div className="font-mono text-sm font-bold tracking-widest text-wave-600 dark:text-wave-400">
                      {wb.access_code}
                    </div>
                  </div>

                  {wb.primary_url && (
                    <button
                      onClick={() => void copyQrLink()}
                      className="inline-flex items-center gap-1.5 rounded-xl border border-zinc-300 px-3 py-2 text-xs font-medium hover:bg-zinc-100 dark:border-charcoal-600 dark:hover:bg-charcoal-800"
                    >
                      {copied ? (
                        <Check className="h-3.5 w-3.5 text-emerald-500" />
                      ) : (
                        <Copy className="h-3.5 w-3.5" />
                      )}
                      {copied ? t.qrDirect.copied : t.qrDirect.copyLink}
                    </button>
                  )}

                  <button
                    onClick={() => void rotateWebBridgeQr()}
                    className="inline-flex items-center gap-1.5 rounded-xl border border-zinc-300 px-3 py-2 text-xs font-medium hover:bg-zinc-100 dark:border-charcoal-600 dark:hover:bg-charcoal-800"
                    title={t.qrDirect.newQr}
                  >
                    <RefreshCw className="h-3.5 w-3.5" />
                    {t.qrDirect.newQr}
                  </button>
                </div>
              </div>

              {/* Output Routing (Phone Only / Mute Laptop) + Security Guard row */}
              <div className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-zinc-200 bg-zinc-50/80 p-3 dark:border-charcoal-700 dark:bg-charcoal-800/40">
                <div className="flex flex-wrap items-center gap-2">
                  <span className="text-xs font-medium text-zinc-500 dark:text-zinc-400">
                    {t.qrDirect.outputRouting}:
                  </span>
                  <div className="inline-flex rounded-lg border border-zinc-200 bg-white p-0.5 dark:border-charcoal-700 dark:bg-charcoal-900">
                    <button
                      onClick={() => void setWebBridgeMuteLaptop(true)}
                      className={`inline-flex items-center gap-1 rounded-md px-2.5 py-1 text-xs font-semibold transition ${
                        wb.mute_desktop_speakers
                          ? "bg-emerald-600 text-white shadow-sm"
                          : "text-zinc-600 hover:text-zinc-900 dark:text-zinc-300 dark:hover:text-white"
                      }`}
                    >
                      <Headphones className="h-3.5 w-3.5" />
                      {t.qrDirect.phoneOnly}
                    </button>
                    <button
                      onClick={() => void setWebBridgeMuteLaptop(false)}
                      className={`inline-flex items-center gap-1 rounded-md px-2.5 py-1 text-xs font-semibold transition ${
                        !wb.mute_desktop_speakers
                          ? "bg-wave-600 text-white shadow-sm"
                          : "text-zinc-600 hover:text-zinc-900 dark:text-zinc-300 dark:hover:text-white"
                      }`}
                    >
                      <Speaker className="h-3.5 w-3.5" />
                      {t.qrDirect.bothDevices}
                    </button>
                  </div>
                </div>

                <div className="flex flex-wrap items-center gap-2">
                  <button
                    onClick={() => void setWebBridgeRequireApproval(!wb.require_approval)}
                    className={`inline-flex items-center gap-1.5 rounded-lg border px-2.5 py-1 text-xs font-semibold transition ${
                      wb.require_approval
                        ? "border-amber-500/50 bg-amber-500/15 text-amber-600 dark:text-amber-400"
                        : "border-zinc-200 bg-white text-zinc-600 hover:bg-zinc-100 dark:border-charcoal-700 dark:bg-charcoal-900 dark:text-zinc-300"
                    }`}
                  >
                    <ShieldCheck className="h-3.5 w-3.5" />
                    {t.qrDirect.requireApproval}: {wb.require_approval ? "ON" : "OFF"}
                  </button>

                  <div className="inline-flex items-center gap-1 rounded-lg border border-zinc-200 bg-white px-2 py-0.5 text-xs dark:border-charcoal-700 dark:bg-charcoal-900">
                    <span className="text-zinc-500 dark:text-zinc-400">{t.qrDirect.maxPhones}:</span>
                    {[1, 2, 4].map((n) => (
                      <button
                        key={n}
                        onClick={() => void setWebBridgeMaxListeners(n)}
                        className={`rounded px-1.5 py-0.5 font-mono font-bold ${
                          wb.max_listeners === n
                            ? "bg-wave-600 text-white"
                            : "text-zinc-500 hover:text-zinc-900 dark:text-zinc-400 dark:hover:text-white"
                        }`}
                      >
                        {n}
                      </button>
                    ))}
                  </div>
                </div>
              </div>

              {/* Optional LAN interface selector if machine has multiple IPs */}
              {wb.available_ips.length > 1 && (
                <div className="flex flex-wrap items-center gap-2 text-xs">
                  <span className="text-zinc-500 dark:text-zinc-400">
                    {t.qrDirect.networkAdapter}:
                  </span>
                  {wb.available_ips.map((ip) => (
                    <button
                      key={ip}
                      onClick={() => void setWebBridgeIp(ip)}
                      className={`rounded-lg border px-2.5 py-1 font-mono text-xs transition ${
                        wb.selected_ip === ip
                          ? "border-wave-500 bg-wave-500/15 text-wave-600 dark:text-wave-400"
                          : "border-zinc-200 text-zinc-600 hover:bg-zinc-100 dark:border-charcoal-700 dark:text-zinc-400 dark:hover:bg-charcoal-800"
                      }`}
                    >
                      {ip}
                    </button>
                  ))}
                </div>
              )}

              {/* Live Volume / Mute / Pause bar for QR Web Stream */}
              <div className="flex flex-wrap items-center gap-3 rounded-xl border border-zinc-200 bg-zinc-50/80 p-3 dark:border-charcoal-700 dark:bg-charcoal-800/50">
                <button
                  onClick={() => void setWebBridgeAudioControls(wb.volume, !wb.muted)}
                  className="flex h-9 w-9 items-center justify-center rounded-lg border border-zinc-300 bg-white hover:bg-zinc-100 dark:border-charcoal-600 dark:bg-charcoal-900 dark:hover:bg-charcoal-800"
                  title={wb.muted ? t.dashboard.unmute : t.dashboard.mute}
                >
                  {wb.muted ? (
                    <VolumeX className="h-4 w-4 text-rose-500" />
                  ) : (
                    <Volume2 className="h-4 w-4 text-wave-500" />
                  )}
                </button>
                <div className="min-w-[140px] flex-1">
                  <div className="flex justify-between text-xs text-zinc-500 dark:text-zinc-400">
                    <span>{t.streaming.volume}</span>
                    <span className="font-mono">{Math.round(wb.volume * 100)}%</span>
                  </div>
                  <input
                    type="range"
                    min={0}
                    max={2}
                    step={0.05}
                    value={wb.volume}
                    onChange={(e) =>
                      void setWebBridgeAudioControls(parseFloat(e.target.value), wb.muted)
                    }
                    className="mt-1 w-full"
                  />
                </div>
                {wb.streaming && (
                  <button
                    onClick={() => void setWebBridgePaused(!wb.paused)}
                    className="inline-flex items-center gap-1.5 rounded-lg border border-zinc-300 bg-white px-3 py-1.5 text-xs font-medium hover:bg-zinc-100 dark:border-charcoal-600 dark:bg-charcoal-900 dark:hover:bg-charcoal-800"
                  >
                    <Pause className="h-3.5 w-3.5" />
                    {wb.paused ? t.dashboard.resume : t.dashboard.pause}
                  </button>
                )}
              </div>
            </div>

            {/* Connected Browser Phones */}
            <div className="rounded-xl border border-zinc-200 bg-white/70 p-3.5 dark:border-charcoal-700 dark:bg-charcoal-950/40">
              <div className="flex items-center justify-between text-xs font-semibold text-zinc-600 dark:text-zinc-300">
                <span>{t.qrDirect.connectedPhones}</span>
                <span className="font-mono text-wave-500">{wb.listeners.length}</span>
              </div>
              {wb.listeners.length === 0 ? (
                <p className="mt-2 text-xs text-zinc-500 dark:text-zinc-400">
                  {t.qrDirect.noPhonesYet}
                </p>
              ) : (
                <div className="mt-2.5 space-y-2">
                  {wb.listeners.map((listener) => (
                    <div
                      key={listener.id}
                      className="flex items-center justify-between gap-2 rounded-lg border border-zinc-200 bg-white px-3 py-2 text-xs dark:border-charcoal-700 dark:bg-charcoal-900"
                    >
                      <div className="flex items-center gap-2.5">
                        <Smartphone className="h-4 w-4 text-wave-500" />
                        <div>
                          <div className="font-semibold">{listener.label}</div>
                          <div className="font-mono text-[11px] text-zinc-500 dark:text-zinc-400">
                            {listener.ip}
                          </div>
                        </div>
                      </div>
                      <div className="flex items-center gap-2">
                        {!listener.approved ? (
                          <>
                            <span className="rounded-md bg-amber-500/15 px-2 py-0.5 font-mono text-[11px] font-bold text-amber-500">
                              #{listener.verify_code}
                            </span>
                            <button
                              onClick={() => void approveWebListener(listener.id, true)}
                              className="inline-flex items-center gap-1 rounded-lg bg-emerald-600 px-2.5 py-1 text-[11px] font-semibold text-white hover:bg-emerald-500"
                            >
                              <Check className="h-3 w-3" />
                              {t.qrDirect.approve}
                            </button>
                            <button
                              onClick={() => void approveWebListener(listener.id, false)}
                              className="inline-flex items-center gap-1 rounded-lg border border-rose-500/40 bg-rose-500/10 px-2 py-1 text-[11px] font-medium text-rose-500 hover:bg-rose-500/20"
                            >
                              <X className="h-3 w-3" />
                              {t.qrDirect.deny}
                            </button>
                          </>
                        ) : (
                          <>
                            <span
                              className={`rounded-full px-2 py-0.5 text-[11px] font-medium ${
                                listener.listening
                                  ? "bg-emerald-500/15 text-emerald-500"
                                  : "bg-zinc-500/15 text-zinc-500"
                              }`}
                            >
                              {listener.listening ? t.qrDirect.listeningTag : t.qrDirect.idleTag}
                            </span>
                            <button
                              onClick={() => void kickWebListener(listener.id)}
                              className="inline-flex items-center gap-1 rounded-lg border border-rose-500/30 bg-rose-500/10 px-2 py-1 text-[11px] font-medium text-rose-500 hover:bg-rose-500/20"
                              title={t.qrDirect.kick}
                            >
                              <X className="h-3 w-3" />
                              {t.qrDirect.kick}
                            </button>
                          </>
                        )}
                      </div>
                    </div>
                  ))}
                </div>
              )}
            </div>
          </div>
        </div>
      </div>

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
                  ? "bg-emerald-500"
                  : session || wb.listeners.length > 0
                  ? "bg-wave-500"
                  : "bg-zinc-400"
              }`}
            />
            {isStreaming
              ? session?.paused || wb.paused
                ? t.status.paused
                : t.status.streaming
              : session || wb.listeners.length > 0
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
              active={Boolean(session?.streaming)}
            />
          </div>
        </div>
      </div>

      {/* Active Native Android Session Card (only shown when native Android app is connected) */}
      {session && (
        <div className="rounded-2xl border border-zinc-200 bg-white p-6 dark:border-charcoal-700 dark:bg-charcoal-900">
          <div className="flex flex-wrap items-center justify-between gap-4">
            <div>
              <h2 className="text-base font-semibold">{t.dashboard.activeSession}</h2>
              <p className="mt-1 text-sm text-zinc-500 dark:text-zinc-400">
                {session.peer_name} •{" "}
                {session.mode ? t.modes[session.mode] : t.status.connected}
              </p>
            </div>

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
          </div>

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
        </div>
      )}

      {/* Optional Native Android App Nearby Devices */}
      <div className="rounded-2xl border border-zinc-200 bg-white p-6 dark:border-charcoal-700 dark:bg-charcoal-900">
        <div className="flex items-center justify-between">
          <div className="flex items-center gap-2.5">
            <h2 className="text-base font-semibold">{t.dashboard.nativeAppSection}</h2>
            <span className="inline-flex items-center gap-1.5 rounded-full bg-wave-500/15 px-2.5 py-0.5 text-xs font-medium text-wave-600 dark:text-wave-400">
              <Radio className="h-3.5 w-3.5" />
              {t.status.scanning}
            </span>
          </div>
          <span className="text-xs text-zinc-500 dark:text-zinc-400">
            {overview.discovered_devices.length}
          </span>
        </div>

        {overview.discovered_devices.length === 0 ? (
          <div className="mt-4 rounded-xl border border-dashed border-zinc-300 p-6 text-center dark:border-charcoal-700">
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
