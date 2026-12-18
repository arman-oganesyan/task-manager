// Interface language. Source strings are Russian (the app's original
// language) and double as dictionary keys; locales/*.json hold English and
// Chinese. Rust reads the same files (src-tauri/src/i18n.rs).
//
// A language change reloads every window instead of re-rendering in place:
// many labels are computed once (column definitions, option lists), and a
// reload guarantees none of them keeps the old language.
import { invoke, isTauri } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

export type Lang = "ru" | "en" | "zh";
type Entry = { en?: string; zh?: string };
type Params = Record<string, string | number>;

const modules = import.meta.glob<Record<string, Entry>>("./locales/*.json", {
  eager: true,
  import: "default",
});
const dictionary: Record<string, Entry> = {};
for (const entries of Object.values(modules))
  Object.assign(dictionary, entries);

const STORAGE_KEY = "tm-language";
const browser = typeof window !== "undefined";

function isLang(value: unknown): value is Lang {
  return value === "ru" || value === "en" || value === "zh";
}

function systemLanguage(): Lang {
  for (const tag of navigator.languages ?? [navigator.language]) {
    const code = tag.toLowerCase();
    if (code.startsWith("ru")) return "ru";
    if (code.startsWith("zh")) return "zh";
    if (code.startsWith("en")) return "en";
  }
  return "en";
}

function initial(): Lang {
  if (!browser) return "ru";
  try {
    const saved = localStorage.getItem(STORAGE_KEY);
    if (isLang(saved)) return saved;
  } catch {
    /* Fall back to the system language. */
  }
  return systemLanguage();
}

export const lang: Lang = initial();

function adopt(next: unknown) {
  if (!isLang(next) || next === lang) return;
  try {
    localStorage.setItem(STORAGE_KEY, next);
  } catch {
    /* The backend still answers current_language after the reload. */
  }
  location.reload();
}

if (browser) {
  document.documentElement.lang = lang === "zh" ? "zh-CN" : lang;
  if (isTauri()) {
    void invoke<Lang>("current_language")
      .then(adopt)
      .catch(() => {});
    void listen<Lang>("language-changed", ({ payload }) => adopt(payload));
  }
}

/** BCP 47 locale for numbers and dates in the current language. */
export function locale(): string {
  return lang === "ru" ? "ru-RU" : lang === "zh" ? "zh-CN" : "en-US";
}

function fill(text: string, params?: Params) {
  if (!params) return text;
  for (const [key, value] of Object.entries(params))
    text = text.replaceAll(`{${key}}`, String(value));
  return text;
}

/**
 * Translates a Russian source string; `{name}` placeholders take params.
 * A `##context` suffix separates equal Russian words with different
 * translations ("Повторить##redo" vs "Повторить") and is never shown.
 */
export function t(ru: string, params?: Params): string {
  const entry = dictionary[ru];
  const source = ru.split("##")[0];
  const text =
    lang === "ru" ? source : (entry?.[lang] ?? entry?.en ?? (warn(ru), source));
  return fill(text, params);
}

const missing = new Set<string>();
function warn(ru: string) {
  if (import.meta.env.DEV && !missing.has(ru)) {
    missing.add(ru);
    console.warn(`[i18n] no ${lang} translation:`, ru);
  }
}

const russianPlural = new Intl.PluralRules("ru-RU");

/**
 * Plural forms: Russian "one|few|many", English "one|other", Chinese one
 * form. `{n}` becomes the formatted count.
 */
export function tn(n: number, forms: string, params?: Params): string {
  const parts = t(forms).split("|");
  let index = 0;
  if (lang === "ru") {
    const rule = russianPlural.select(n);
    index = rule === "one" ? 0 : rule === "many" ? 2 : 1;
  } else if (lang === "en") index = n === 1 ? 0 : 1;
  const text = parts[Math.min(index, parts.length - 1)];
  return fill(text.replaceAll("{n}", formatNumber(n)), params);
}

export function formatNumber(n: number, options?: Intl.NumberFormatOptions) {
  return n.toLocaleString(locale(), { maximumFractionDigits: 1, ...options });
}
