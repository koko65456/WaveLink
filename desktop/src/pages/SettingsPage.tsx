import { useState, useEffect } from "react";
import { Save } from "lucide-react";
import { useWaveLinkStore } from "../store/useWaveLinkStore";
import { translations } from "../i18n/translations";

export function SettingsPage() {
  const { overview, updateSettings } = useWaveLinkStore();
  const [nameDraft, setNameDraft] = useState("");

  useEffect(() => {
    if (overview) {
      setNameDraft(overview.settings.device_name);
    }
  }, [overview?.settings.device_name]);

  if (!overview) return null;
  const s = overview.settings;
  const t = translations[s.language].settings;

  return (
    <div className="space-y-6">
      <h1 className="text-xl font-semibold">{t.title}</h1>

      <section className="space-y-5 rounded-2xl border border-zinc-200 bg-white p-6 dark:border-charcoal-700 dark:bg-charcoal-900">
        <div>
          <label className="text-xs font-medium text-zinc-500 dark:text-zinc-400">
            {t.deviceName}
          </label>
          <div className="mt-2 flex gap-2">
            <input
              value={nameDraft}
              onChange={(e) => setNameDraft(e.target.value)}
              maxLength={64}
              className="flex-1 rounded-xl border border-zinc-300 bg-transparent px-3.5 py-2 text-sm dark:border-charcoal-600"
            />
            <button
              onClick={() => void updateSettings({ device_name: nameDraft })}
              className="inline-flex items-center gap-1.5 rounded-xl bg-wave-600 px-4 py-2 text-sm font-medium text-white hover:bg-wave-500"
            >
              <Save className="h-4 w-4" />
              {t.saveName}
            </button>
          </div>
        </div>

        <div className="grid grid-cols-1 gap-4 md:grid-cols-2">
          <div>
            <label className="text-xs font-medium text-zinc-500 dark:text-zinc-400">
              {t.theme}
            </label>
            <div className="mt-2 grid grid-cols-2 gap-2">
              <button
                onClick={() => void updateSettings({ theme: "dark" })}
                className={`rounded-xl border py-2 text-sm font-medium ${
                  s.theme === "dark"
                    ? "border-wave-500 bg-wave-500/15 text-wave-500"
                    : "border-zinc-200 dark:border-charcoal-700"
                }`}
              >
                {t.dark}
              </button>
              <button
                onClick={() => void updateSettings({ theme: "light" })}
                className={`rounded-xl border py-2 text-sm font-medium ${
                  s.theme === "light"
                    ? "border-wave-500 bg-wave-500/15 text-wave-500"
                    : "border-zinc-200 dark:border-charcoal-700"
                }`}
              >
                {t.light}
              </button>
            </div>
          </div>

          <div>
            <label className="text-xs font-medium text-zinc-500 dark:text-zinc-400">
              {t.language}
            </label>
            <div className="mt-2 grid grid-cols-2 gap-2">
              <button
                onClick={() => void updateSettings({ language: "en" })}
                className={`rounded-xl border py-2 text-sm font-medium ${
                  s.language === "en"
                    ? "border-wave-500 bg-wave-500/15 text-wave-500"
                    : "border-zinc-200 dark:border-charcoal-700"
                }`}
              >
                English (LTR)
              </button>
              <button
                onClick={() => void updateSettings({ language: "ar" })}
                className={`rounded-xl border py-2 text-sm font-medium ${
                  s.language === "ar"
                    ? "border-wave-500 bg-wave-500/15 text-wave-500"
                    : "border-zinc-200 dark:border-charcoal-700"
                }`}
              >
                العربية (RTL)
              </button>
            </div>
          </div>
        </div>

        <div className="space-y-3 border-t border-zinc-200 pt-4 dark:border-charcoal-700">
          <label className="flex items-center justify-between gap-4 text-sm">
            <span>{t.startup}</span>
            <input
              type="checkbox"
              checked={s.launch_on_startup}
              onChange={(e) => void updateSettings({ launch_on_startup: e.target.checked })}
              className="h-4 w-4 accent-wave-600"
            />
          </label>
          <label className="flex items-center justify-between gap-4 text-sm">
            <span>{t.minimizeToTray}</span>
            <input
              type="checkbox"
              checked={s.minimize_to_tray}
              onChange={(e) => void updateSettings({ minimize_to_tray: e.target.checked })}
              className="h-4 w-4 accent-wave-600"
            />
          </label>
          <label className="flex items-center justify-between gap-4 text-sm">
            <span>{t.udpFallback}</span>
            <input
              type="checkbox"
              checked={s.udp_fallback_discovery}
              onChange={(e) =>
                void updateSettings({ udp_fallback_discovery: e.target.checked })
              }
              className="h-4 w-4 accent-wave-600"
            />
          </label>
        </div>
      </section>
    </div>
  );
}
