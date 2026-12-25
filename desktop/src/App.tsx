import { useEffect } from "react";
import {
  LayoutDashboard,
  Speaker,
  Sliders,
  ShieldCheck,
  Activity,
  Settings,
  AlertCircle,
  X,
} from "lucide-react";
import { useWaveLinkStore, type NavTab } from "./store/useWaveLinkStore";
import { translations } from "./i18n/translations";
import { WaveLinkLogo } from "./components/WaveLinkLogo";
import { PairingModal } from "./components/PairingModal";
import { DashboardPage } from "./pages/DashboardPage";
import { AudioDevicesPage } from "./pages/AudioDevicesPage";
import { StreamingPage } from "./pages/StreamingPage";
import { TrustedDevicesPage } from "./pages/TrustedDevicesPage";
import { DiagnosticsPage } from "./pages/DiagnosticsPage";
import { SettingsPage } from "./pages/SettingsPage";

export function App() {
  const { tab, setTab, overview, loading, error, clearError, init, respondToPairing } =
    useWaveLinkStore();

  useEffect(() => {
    let cleanup: (() => void) | undefined;
    void init().then((fn) => {
      cleanup = fn;
    });
    return () => {
      cleanup?.();
    };
  }, [init]);

  const lang = overview?.settings.language ?? "en";
  const t = translations[lang];

  const navItems: { id: NavTab; label: string; icon: typeof LayoutDashboard }[] = [
    { id: "dashboard", label: t.nav.dashboard, icon: LayoutDashboard },
    { id: "audio_devices", label: t.nav.audioDevices, icon: Speaker },
    { id: "streaming", label: t.nav.streaming, icon: Sliders },
    { id: "trusted_devices", label: t.nav.trustedDevices, icon: ShieldCheck },
    { id: "diagnostics", label: t.nav.diagnostics, icon: Activity },
    { id: "settings", label: t.nav.settings, icon: Settings },
  ];

  return (
    <div className="flex min-h-screen bg-zinc-50 text-zinc-900 dark:bg-charcoal-950 dark:text-zinc-100">
      {/* Sidebar */}
      <aside className="flex w-64 shrink-0 flex-col border-e border-zinc-200 bg-white p-4 dark:border-charcoal-800 dark:bg-charcoal-900">
        <div className="flex items-center gap-3 px-2 py-2">
          <WaveLinkLogo size={36} />
          <div>
            <div className="text-base font-bold tracking-tight">WaveLink</div>
            <div className="text-[11px] text-zinc-500 dark:text-zinc-400">{t.slogan}</div>
          </div>
        </div>

        <nav className="mt-6 flex-1 space-y-1">
          {navItems.map((item) => {
            const Icon = item.icon;
            const active = tab === item.id;
            return (
              <button
                key={item.id}
                onClick={() => setTab(item.id)}
                className={`flex w-full items-center gap-3 rounded-xl px-3.5 py-2.5 text-sm font-medium transition-colors ${
                  active
                    ? "bg-wave-600 text-white"
                    : "text-zinc-600 hover:bg-zinc-100 dark:text-zinc-300 dark:hover:bg-charcoal-800"
                }`}
              >
                <Icon className="h-4 w-4" />
                <span>{item.label}</span>
              </button>
            );
          })}
        </nav>

        {overview && (
          <div className="rounded-xl border border-zinc-200 p-3 text-xs text-zinc-500 dark:border-charcoal-700 dark:bg-charcoal-800/40 dark:text-zinc-400">
            <div className="font-medium text-zinc-700 dark:text-zinc-200">
              {overview.device_name}
            </div>
            <div className="mt-1 font-mono text-[11px]">ID: {overview.fingerprint}</div>
          </div>
        )}
      </aside>

      {/* Main Content */}
      <main className="flex-1 overflow-y-auto p-6 md:p-8">
        {error && (
          <div className="mb-5 flex items-center justify-between gap-3 rounded-xl border border-rose-500/40 bg-rose-500/10 px-4 py-3 text-sm text-rose-600 dark:text-rose-400">
            <div className="flex items-center gap-2.5">
              <AlertCircle className="h-4 w-4 shrink-0" />
              <span>{error}</span>
            </div>
            <button onClick={clearError} className="rounded p-1 hover:bg-rose-500/20">
              <X className="h-4 w-4" />
            </button>
          </div>
        )}

        {loading && !overview ? (
          <div className="flex h-64 items-center justify-center text-sm text-zinc-500">
            Initializing WaveLink Engine...
          </div>
        ) : (
          <>
            {tab === "dashboard" && <DashboardPage />}
            {tab === "audio_devices" && <AudioDevicesPage />}
            {tab === "streaming" && <StreamingPage />}
            {tab === "trusted_devices" && <TrustedDevicesPage />}
            {tab === "diagnostics" && <DiagnosticsPage />}
            {tab === "settings" && <SettingsPage />}
          </>
        )}
      </main>

      {overview?.pending_pairing && (
        <PairingModal
          prompt={overview.pending_pairing}
          lang={lang}
          onRespond={(sid, ok) => void respondToPairing(sid, ok)}
        />
      )}
    </div>
  );
}
export default App;
