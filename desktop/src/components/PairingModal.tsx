import { ShieldCheck, X, Check } from "lucide-react";
import type { PendingPairingPrompt } from "../types/wavelink";
import { translations, type Language } from "../i18n/translations";

interface PairingModalProps {
  prompt: PendingPairingPrompt;
  lang: Language;
  onRespond: (sessionIdHex: string, approve: boolean) => void;
}

export function PairingModal({ prompt, lang, onRespond }: PairingModalProps) {
  const t = translations[lang].pairing;
  const formattedCode = `${prompt.pairing_code.slice(0, 3)} ${prompt.pairing_code.slice(3)}`;

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/70 p-4">
      <div className="w-full max-w-md rounded-2xl border border-charcoal-600 bg-white p-6 dark:bg-charcoal-900">
        <div className="flex items-center gap-3">
          <div className="flex h-11 w-11 items-center justify-center rounded-xl bg-wave-500/15 text-wave-500">
            <ShieldCheck className="h-6 w-6" />
          </div>
          <div>
            <h2 className="text-lg font-semibold">{t.title}</h2>
            <p className="text-xs text-zinc-500 dark:text-zinc-400">
              {prompt.peer_name} ({prompt.peer_platform})
            </p>
          </div>
        </div>

        <p className="mt-4 text-sm text-zinc-600 dark:text-zinc-300">{t.subtitle}</p>

        <div className="mt-4 rounded-xl border border-wave-500/40 bg-wave-500/10 py-5 text-center">
          <div className="font-mono text-4xl font-bold tracking-[0.25em] text-wave-500 dark:text-wave-400">
            {formattedCode}
          </div>
          <div className="mt-2 text-xs text-zinc-500 dark:text-zinc-400">
            {t.sasLabel}: <span className="font-mono font-medium">{prompt.sas_code}</span>
          </div>
        </div>

        <div className="mt-6 flex items-center justify-end gap-3">
          <button
            onClick={() => onRespond(prompt.session_id_hex, false)}
            className="inline-flex items-center gap-2 rounded-xl border border-zinc-300 px-4 py-2.5 text-sm font-medium text-zinc-700 hover:bg-zinc-100 dark:border-charcoal-600 dark:text-zinc-200 dark:hover:bg-charcoal-800"
          >
            <X className="h-4 w-4" />
            {t.reject}
          </button>
          <button
            onClick={() => onRespond(prompt.session_id_hex, true)}
            className="inline-flex items-center gap-2 rounded-xl bg-wave-600 px-5 py-2.5 text-sm font-medium text-white hover:bg-wave-500"
          >
            <Check className="h-4 w-4" />
            {t.approve}
          </button>
        </div>
      </div>
    </div>
  );
}
