interface AudioLevelMeterProps {
  label: string;
  rms: number;
  active: boolean;
}

export function AudioLevelMeter({ label, rms, active }: AudioLevelMeterProps) {
  const pct = Math.min(100, Math.max(0, Math.round(rms * 140)));
  const isHot = pct > 88;
  return (
    <div className="space-y-1.5">
      <div className="flex items-center justify-between text-xs text-zinc-500 dark:text-zinc-400">
        <span>{label}</span>
        <span className="font-mono">{active ? `${pct}%` : "0%"}</span>
      </div>
      <div className="h-2.5 w-full overflow-hidden rounded-full bg-zinc-200 dark:bg-charcoal-700">
        <div
          className={`h-full rounded-full transition-all duration-75 ${
            isHot
              ? "bg-rose-500"
              : "bg-gradient-to-r from-wave-600 via-wave-500 to-wave-400"
          }`}
          style={{ width: `${active ? pct : 0}%` }}
        />
      </div>
    </div>
  );
}
