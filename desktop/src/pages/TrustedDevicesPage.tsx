import { useState } from "react";
import { ShieldCheck, ShieldOff, Trash2, Pencil, Check } from "lucide-react";
import { useWaveLinkStore } from "../store/useWaveLinkStore";
import { translations } from "../i18n/translations";

export function TrustedDevicesPage() {
  const {
    overview,
    renameTrustedDevice,
    setTrustedAutoConnect,
    revokeTrustedDevice,
    removeTrustedDevice,
  } = useWaveLinkStore();
  const [editingId, setEditingId] = useState<string | null>(null);
  const [draftName, setDraftName] = useState("");

  if (!overview) return null;
  const t = translations[overview.settings.language].trusted;

  return (
    <div className="space-y-6">
      <div>
        <h1 className="text-xl font-semibold">{t.title}</h1>
        <p className="mt-1 text-sm text-zinc-500 dark:text-zinc-400">{t.subtitle}</p>
      </div>

      {overview.trusted_devices.length === 0 ? (
        <div className="rounded-2xl border border-dashed border-zinc-300 bg-white p-10 text-center text-sm text-zinc-500 dark:border-charcoal-700 dark:bg-charcoal-900 dark:text-zinc-400">
          {t.empty}
        </div>
      ) : (
        <div className="space-y-3">
          {overview.trusted_devices.map((dev) => {
            const displayName = dev.custom_alias || dev.device_name;
            const isEditing = editingId === dev.device_id;
            return (
              <div
                key={dev.device_id}
                className="flex flex-wrap items-center justify-between gap-4 rounded-2xl border border-zinc-200 bg-white p-5 dark:border-charcoal-700 dark:bg-charcoal-900"
              >
                <div className="flex items-center gap-3.5">
                  <div
                    className={`flex h-11 w-11 items-center justify-center rounded-xl ${
                      dev.revoked
                        ? "bg-rose-500/15 text-rose-500"
                        : "bg-wave-500/15 text-wave-500"
                    }`}
                  >
                    {dev.revoked ? (
                      <ShieldOff className="h-5 w-5" />
                    ) : (
                      <ShieldCheck className="h-5 w-5" />
                    )}
                  </div>
                  <div>
                    {isEditing ? (
                      <div className="flex items-center gap-2">
                        <input
                          value={draftName}
                          onChange={(e) => setDraftName(e.target.value)}
                          className="rounded-lg border border-wave-500 bg-transparent px-2.5 py-1 text-sm"
                        />
                        <button
                          onClick={() => {
                            void renameTrustedDevice(dev.device_id, draftName);
                            setEditingId(null);
                          }}
                          className="rounded-lg bg-wave-600 p-1.5 text-white"
                        >
                          <Check className="h-4 w-4" />
                        </button>
                      </div>
                    ) : (
                      <div className="flex items-center gap-2 font-medium">
                        <span>{displayName}</span>
                        {dev.revoked && (
                          <span className="rounded-full bg-rose-500/15 px-2 py-0.5 text-xs text-rose-500">
                            {t.revoked}
                          </span>
                        )}
                      </div>
                    )}
                    <div className="mt-0.5 font-mono text-xs text-zinc-500">
                      {dev.platform.toUpperCase()} • {t.fingerprint}: {dev.fingerprint}
                    </div>
                  </div>
                </div>

                <div className="flex flex-wrap items-center gap-3">
                  {!dev.revoked && (
                    <label className="flex items-center gap-2 text-xs">
                      <input
                        type="checkbox"
                        checked={dev.auto_connect}
                        onChange={(e) =>
                          void setTrustedAutoConnect(dev.device_id, e.target.checked)
                        }
                        className="h-4 w-4 accent-wave-600"
                      />
                      {t.autoConnect}
                    </label>
                  )}

                  <button
                    onClick={() => {
                      setEditingId(dev.device_id);
                      setDraftName(displayName);
                    }}
                    className="inline-flex items-center gap-1 rounded-lg border border-zinc-300 px-2.5 py-1.5 text-xs hover:bg-zinc-100 dark:border-charcoal-600 dark:hover:bg-charcoal-800"
                  >
                    <Pencil className="h-3.5 w-3.5" />
                    {t.rename}
                  </button>

                  {!dev.revoked && (
                    <button
                      onClick={() => void revokeTrustedDevice(dev.device_id)}
                      className="rounded-lg border border-amber-500/40 bg-amber-500/10 px-2.5 py-1.5 text-xs text-amber-500 hover:bg-amber-500/20"
                    >
                      {t.revoke}
                    </button>
                  )}

                  <button
                    onClick={() => void removeTrustedDevice(dev.device_id)}
                    className="inline-flex items-center gap-1 rounded-lg border border-rose-500/40 bg-rose-500/10 px-2.5 py-1.5 text-xs text-rose-500 hover:bg-rose-500/20"
                  >
                    <Trash2 className="h-3.5 w-3.5" />
                    {t.remove}
                  </button>
                </div>
              </div>
            );
          })}
        </div>
      )}
    </div>
  );
}
