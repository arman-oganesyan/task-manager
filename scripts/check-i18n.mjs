#!/usr/bin/env node
// Checks that every string passed to t()/tn() (frontend) and tr!/trf/trn
// (Rust) has English and Chinese translations, and lists Russian text left
// outside those calls. Exit code 1 on any problem.
import { readFileSync, readdirSync, statSync } from "node:fs";
import { join, relative } from "node:path";

const root = new URL("..", import.meta.url).pathname;
const localeDir = join(root, "src/lib/i18n/locales");
const dictionary = {};
const conflicts = [];
for (const file of readdirSync(localeDir).filter((f) => f.endsWith(".json")))
  for (const [key, value] of Object.entries(
    JSON.parse(readFileSync(join(localeDir, file), "utf8")),
  )) {
    const known = dictionary[key];
    if (known && (known.en !== value.en || known.zh !== value.zh))
      conflicts.push(
        `${file}: "${key}" translated differently in another file; add a ##context suffix to one key`,
      );
    dictionary[key] = value;
  }

function walk(dir, extensions, out = []) {
  for (const name of readdirSync(dir)) {
    const path = join(dir, name);
    if (statSync(path).isDirectory()) walk(path, extensions, out);
    else if (extensions.some((e) => name.endsWith(e))) out.push(path);
  }
  return out;
}

const literal = String.raw`("(?:[^"\\]|\\.)*"|'(?:[^'\\]|\\.)*'|\`(?:[^\`\\$]|\\.)*\`)`;
const frontendCall = new RegExp(
  String.raw`\b(?:t\(|tn\([^,()]*(?:\([^()]*\))?[^,()]*,)\s*` + literal,
  "g",
);
const rustCall = new RegExp(
  String.raw`(?:\btr!\(|\btrf\(|\btrn\([^,]*,)\s*("(?:[^"\\]|\\.)*")`,
  "g",
);

function unquote(token) {
  const body = token.slice(1, -1);
  return body.replace(/\\(.)/g, (_, c) =>
    c === "n" ? "\n" : c === "t" ? "\t" : c,
  );
}

const problems = [...conflicts];
const keys = new Set();
const cyrillic = /[А-Яа-яЁё]/;

function check(path, text, pattern, stripTests) {
  let rest = text;
  for (const match of text.matchAll(pattern)) {
    const key = unquote(match[1]);
    keys.add(key);
    const entry = dictionary[key];
    for (const lang of ["en", "zh"])
      if (!entry?.[lang])
        problems.push(`${relative(root, path)}: no ${lang}: ${key}`);
    rest = rest.replace(match[0], "");
  }
  if (stripTests) rest = rest.split(/#\[cfg\(test\)\]\s*mod tests/)[0];
  // Russian kept on purpose (ids, text matched in other apps' Russian UI).
  rest = rest
    .split("\n")
    .filter((line) => !line.includes("i18n-ignore"))
    .join("\n");
  rest = rest
    .replace(/\/\*[\s\S]*?\*\//g, "")
    .replace(/<!--[\s\S]*?-->/g, "")
    .replace(/(^|[^:"'`])\/\/.*$/gm, "$1");
  rest.split("\n").forEach((line) => {
    // Language names stay in their own language in the language picker.
    if (cyrillic.test(line) && !line.includes(">Русский<"))
      problems.push(`${relative(root, path)}: untranslated: ${line.trim()}`);
  });
}

for (const path of walk(join(root, "src"), [".svelte", ".ts", ".js"]))
  if (!path.includes("/i18n/"))
    check(path, readFileSync(path, "utf8"), frontendCall, false);
for (const path of walk(join(root, "src-tauri/src"), [".rs"]))
  if (!path.endsWith("/i18n.rs"))
    check(path, readFileSync(path, "utf8"), rustCall, true);

const only = process.argv[2];
const shown = only ? problems.filter((p) => p.includes(only)) : problems;
for (const problem of shown) console.log(problem);
console.log(
  `${keys.size} strings used, ${Object.keys(dictionary).length} in dictionaries, ${shown.length} problems${only ? ` in ${only}` : ""}`,
);
process.exit(shown.length ? 1 : 0);
