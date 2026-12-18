/**
 * CPU load expressed in cores, in Russian ("5,5 ядра", "1 ядро", "16 ядер").
 * @param {number} value
 */
export function cores(value) {
  const v = Math.max(0, Number(value) || 0);
  const rounded = Math.round(v * 10) / 10;
  const text = rounded.toLocaleString("ru-RU", { maximumFractionDigits: 1 });
  if (!Number.isInteger(rounded)) return `${text} ядра`;
  const n = rounded % 100;
  const last = n % 10;
  if (n >= 11 && n <= 14) return `${text} ядер`;
  if (last === 1) return `${text} ядро`;
  if (last >= 2 && last <= 4) return `${text} ядра`;
  return `${text} ядер`;
}

/**
 * @param {number} load cores
 * @param {{max_cores:number, shared_cores:number} | null} limits
 * @returns {"ok" | "warn" | "over"}
 */
export function coreLoadTone(load, limits) {
  if (!limits) return "ok";
  if (load > limits.max_cores) return "over";
  if (load > limits.shared_cores) return "warn";
  return "ok";
}

/** @param {"ok" | "warn" | "over"} tone */
export function toneClass(tone) {
  return tone === "over"
    ? "text-red-400"
    : tone === "warn"
      ? "text-amber-400"
      : "text-foreground";
}
