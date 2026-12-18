// Disk explorer state shared by the storage card and the cleanup dialog.
import { writable } from "svelte/store";
import { invoke, isTauri } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { t, locale } from "$lib/i18n";

export interface ScanProgress {
  running: boolean;
  /** "load" | "changes" | "update" | "full" while running. */
  phase: string;
  files: number;
  bytes: number;
  current: string;
  /** Folders re-read by an update. */
  changed: number;
  finished_at: number | null;
  total: number | null;
  folders: number | null;
  errors: number | null;
  /** How the last pass went: "loaded" | "updated" | "full". */
  last: string | null;
  home: string;
}

export interface FileItem {
  path: string;
  name: string;
  size: number;
  used: number | null;
  modified: number | null;
}

export interface Leftover {
  path: string;
  size: number | null;
  exact: boolean;
}

export interface AppItem {
  path: string;
  name: string;
  bundle_id: string | null;
  version: string | null;
  size: number;
  last_used: number | null;
  running: boolean;
  system: boolean;
  leftovers: Leftover[];
}

export interface JunkItem {
  category: string;
  note: string;
  path: string;
  name: string;
  size: number;
}

export interface FolderEntry {
  path: string;
  name: string;
  size: number;
  has_children: boolean;
}

export interface FolderView {
  path: string;
  name: string;
  size: number;
  parent: string | null;
  folders: FolderEntry[];
  files: FileItem[];
  other: number;
}

export interface RemoveOutcome {
  path: string;
  ok: boolean;
  error: string | null;
  freed: number;
}

export const diskCleanupOpen = writable(false);
export const scanProgress = writable<ScanProgress | null>(null);
export const scanError = writable<string | null>(null);
/** Bumped whenever the cached scan changes, so open tabs reload their lists. */
export const scanVersion = writable(0);

let listening: Promise<void> | null = null;

export function watchScan() {
  if (!isTauri()) return Promise.resolve();
  listening ??= (async () => {
    await listen<ScanProgress>("disk-scan-progress", ({ payload }) =>
      scanProgress.set(payload),
    );
    // The saved scan was loaded or brought up to date: lists can reload.
    await listen<ScanProgress>("disk-scan-updated", ({ payload }) => {
      scanProgress.set(payload);
      scanVersion.update((v) => v + 1);
    });
    await listen<{ progress: ScanProgress; error: string | null }>(
      "disk-scan-done",
      ({ payload }) => {
        scanProgress.set(payload.progress);
        scanError.set(payload.error);
      },
    );
    scanProgress.set(await invoke<ScanProgress>("disk_scan_status"));
  })();
  return listening;
}

/** Update the saved scan from what changed since; `full` walks everything anew. */
export async function startScan(full = false) {
  scanError.set(null);
  try {
    scanProgress.set(await invoke<ScanProgress>("disk_scan_start", { full }));
  } catch (error) {
    scanError.set(String(error));
  }
}

export const cancelScan = () => invoke("disk_scan_cancel");

export function removeItems(paths: string[], permanent: boolean) {
  return invoke<RemoveOutcome[]>("remove_items", { paths, permanent });
}

export const revealInFinder = (path: string) =>
  invoke("reveal_in_finder", { path });

const relative = new Intl.RelativeTimeFormat(locale(), { numeric: "auto" });

/** "3 месяца назад" for a unix-seconds timestamp. */
export function ago(seconds: number | null) {
  if (!seconds) return t("нет данных");
  const diff = seconds - Date.now() / 1000;
  const abs = Math.abs(diff);
  const steps: [number, Intl.RelativeTimeFormatUnit][] = [
    [60, "second"],
    [3600, "minute"],
    [86400, "hour"],
    [86400 * 30, "day"],
    [86400 * 365, "month"],
    [Infinity, "year"],
  ];
  const sizes: Record<string, number> = {
    second: 1,
    minute: 60,
    hour: 3600,
    day: 86400,
    month: 86400 * 30,
    year: 86400 * 365,
  };
  const [, unit] = steps.find(([limit]) => abs < limit)!;
  return relative.format(Math.round(diff / sizes[unit]), unit);
}

export function shortPath(path: string, home: string | undefined) {
  return home && path.startsWith(home) ? `~${path.slice(home.length)}` : path;
}

export function parentOf(path: string) {
  const index = path.lastIndexOf("/");
  return index > 0 ? path.slice(0, index) : "/";
}
