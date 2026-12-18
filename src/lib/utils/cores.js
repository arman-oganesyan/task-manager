import { tn } from "$lib/i18n";

/**
 * CPU load expressed in cores ("5,5 ядра", "1 ядро", "16 ядер" in Russian).
 * @param {number} value
 */
export function cores(value) {
  const v = Math.max(0, Number(value) || 0);
  const rounded = Math.round(v * 10) / 10;
  return tn(rounded, "{n} ядро|{n} ядра|{n} ядер");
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
