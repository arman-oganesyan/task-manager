// Picks a placeholder icon for a process that has no app bundle icon.
// "agent": a Claude Code or Codex CLI session; "system": a macOS or other
// background service (root, a "_role" account, a system path, or a process
// whose command line we cannot read); "console": everything else, which in
// practice is a script or terminal program started by the user.
import { t } from "$lib/i18n";

const AGENTS = new Set(["claude", "codex"]);
const SYSTEM_PREFIXES = [
  "/System/",
  "/usr/libexec/",
  "/usr/sbin/",
  "/sbin/",
  "/Library/Apple/",
];

/**
 * @param {{ name?: string, command?: string, user?: string } | null | undefined} process
 * @returns {"agent" | "system" | "console"}
 */
export function processKind(process) {
  if (!process) return "console";
  const command = (process.command ?? "").trim();
  const exe = command.split(/\s+/)[0] ?? "";
  const base = exe.split("/").pop()?.toLowerCase() ?? "";
  if (AGENTS.has((process.name ?? "").toLowerCase()) || AGENTS.has(base))
    return "agent";
  const user = process.user ?? "";
  if (
    !command ||
    user === "root" ||
    user.startsWith("_") ||
    SYSTEM_PREFIXES.some((p) => exe.startsWith(p))
  )
    return "system";
  return "console";
}

export const PROCESS_KIND_TITLE = {
  agent: t("Агент Claude или Codex"),
  system: t("Служба macOS или фоновая служба"),
  console: t("Скрипт или консольная программа"),
};
