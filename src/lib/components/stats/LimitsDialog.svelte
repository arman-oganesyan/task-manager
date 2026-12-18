<script lang="ts">
  import * as Dialog from "$lib/components/ui/dialog/index.js";
  import { t } from "$lib/i18n";
  import { Button } from "$lib/components/ui/button/index.js";
  import { invoke } from "@tauri-apps/api/core";
  import type {
    CpuLimits,
    LimitRule,
    LimitsConfig,
    ProcessGroup,
  } from "$lib/types";
  import { formatBytes } from "$lib/utils";
  import { cores } from "$lib/utils/cores.js";

  let {
    open = $bindable(false),
    groups = [],
    limits = null,
    memoryTotal = 0,
  }: {
    open?: boolean;
    groups: ProcessGroup[];
    limits: CpuLimits | null;
    memoryTotal?: number;
  } = $props();

  type Field = keyof LimitRule;
  const FIELDS: { key: Field; label: string }[] = [
    { key: "cpu_pct", label: t("Процессор") },
    { key: "mem_pct", label: t("Память") },
    { key: "gpu_pct", label: t("Видеокарта") },
  ];
  const PRESETS = [90, 80, 70, 50];

  let config = $state<LimitsConfig | null>(null);
  let error = $state<string | null>(null);
  let saving = $state(false);

  // Load fresh settings each time the dialog opens; edits stay local until saved.
  $effect(() => {
    if (!open) return;
    error = null;
    invoke<LimitsConfig>("get_limits_config")
      .then((c) => (config = structuredClone(c)))
      .catch((e) => (error = String(e)));
  });

  /** Groups visible now plus groups that only exist in saved settings. */
  const rows = $derived.by(() => {
    if (!config) return [];
    const live = groups.filter((g) => g.kind !== "system");
    const known = new Set(live.map((g) => g.key));
    const saved = [...Object.keys(config.groups), ...config.exceptions].filter(
      (k) => !known.has(k),
    );
    return [
      ...live
        .slice(0, 30)
        .map((g) => ({ key: g.key, label: g.label, live: g })),
      ...[...new Set(saved)].map((k) => ({
        key: k,
        label: k.replace(/^(app|claude|codex|script):/, ""),
        live: null as ProcessGroup | null,
      })),
    ];
  });

  function hint(field: Field, pct: number | null | undefined) {
    if (pct == null) return t("без лимита");
    if (field === "cpu_pct" && limits)
      return `≈ ${cores((pct / 100) * limits.total_cores)}`;
    if (field === "mem_pct" && memoryTotal)
      return `≈ ${formatBytes((pct / 100) * memoryTotal)}`;
    return t("{pct}% времени", { pct });
  }

  function parse(value: string): number | null {
    const n = Number(value.replace(",", "."));
    return value.trim() === "" || !Number.isFinite(n) ? null : n;
  }

  function setGroup(key: string, field: Field, value: number | null) {
    if (!config) return;
    const rule = config.groups[key] ?? {
      cpu_pct: null,
      mem_pct: null,
      gpu_pct: null,
    };
    rule[field] = value;
    if (rule.cpu_pct == null && rule.mem_pct == null && rule.gpu_pct == null)
      delete config.groups[key];
    else config.groups[key] = rule;
  }

  function toggleException(key: string) {
    if (!config) return;
    config.exceptions = config.exceptions.includes(key)
      ? config.exceptions.filter((k) => k !== key)
      : [...config.exceptions, key];
  }

  async function save() {
    if (!config) return;
    saving = true;
    error = null;
    try {
      await invoke("set_limits_config", { config });
      open = false;
    } catch (e) {
      error = String(e);
    } finally {
      saving = false;
    }
  }
</script>

<Dialog.Root bind:open>
  <Dialog.Content
    class="max-h-[85vh] overflow-y-auto"
    style="max-width:min(calc(100vw - 2rem),860px)"
  >
    <Dialog.Header>
      <Dialog.Title>{t("Лимиты для групп")}</Dialog.Title>
      <Dialog.Description>
        {t(
          "Проценты считаются от всего Mac. Процессор сверх лимита притормаживается короткими паузами. Память и видеокарту macOS ограничить не даёт: при превышении приходит предупреждение. Никогда не тормозятся: процессы macOS, процессы в окне терминала, сам Task Manager и процессы, запущенные с переменной NEOHTOP_NO_THROTTLE=1.",
        )}
      </Dialog.Description>
    </Dialog.Header>

    {#if !config}
      <p class="text-sm text-muted-foreground">{error ?? t("Загружаю…")}</p>
    {:else}
      <label class="flex items-center gap-2 text-sm font-medium">
        <input type="checkbox" bind:checked={config.enabled} class="size-4" />
        {t("Ограничения включены")}
      </label>

      <section class="space-y-2">
        <h3 class="text-sm font-semibold">
          {t("Общий лимит для каждой группы")}
        </h3>
        <div class="grid grid-cols-3 gap-3">
          {#each FIELDS as f}
            <div class="rounded-lg border p-3">
              <div class="text-xs text-muted-foreground">{f.label}</div>
              <div class="mt-1 flex items-center gap-1">
                <input
                  class="h-8 w-20 rounded-md border bg-transparent px-2 text-sm tabular-nums"
                  inputmode="decimal"
                  placeholder={t("нет")}
                  value={config.default[f.key] ?? ""}
                  oninput={(e) =>
                    config &&
                    (config.default[f.key] = parse(e.currentTarget.value))}
                />%
                <span
                  class="ml-auto text-[11px] text-muted-foreground tabular-nums"
                  >{hint(f.key, config.default[f.key])}</span
                >
              </div>
              <div class="mt-2 flex flex-wrap gap-1">
                {#each PRESETS as p}<button
                    type="button"
                    class={`rounded px-1.5 py-0.5 text-[11px] tabular-nums ${config.default[f.key] === p ? "bg-primary text-primary-foreground" : "bg-muted hover:bg-muted/70"}`}
                    onclick={() => config && (config.default[f.key] = p)}
                    >{p}%</button
                  >{/each}<button
                  type="button"
                  class="rounded bg-muted px-1.5 py-0.5 text-[11px] hover:bg-muted/70"
                  onclick={() => config && (config.default[f.key] = null)}
                  >{t("нет")}</button
                >
              </div>
            </div>
          {/each}
        </div>
      </section>

      <section class="space-y-2">
        <h3 class="text-sm font-semibold">
          {t("Свои лимиты и исключения")}
        </h3>
        <p class="text-xs text-muted-foreground">
          {t(
            "Пустое поле: действует общий лимит. Исключения не ограничиваются вообще.",
          )}
        </p>
        <table class="w-full text-xs">
          <thead class="text-muted-foreground">
            <tr>
              <th class="py-1 text-left font-normal">{t("Группа")}</th>
              {#each FIELDS as f}<th class="w-24 py-1 text-left font-normal"
                  >{f.label}, %</th
                >{/each}
              <th class="w-24 py-1 text-center font-normal">
                {t("Исключение")}
              </th>
            </tr>
          </thead>
          <tbody>
            {#each rows as row (row.key)}
              {@const excepted = config.exceptions.includes(row.key)}
              <tr class="border-t">
                <td class="max-w-0 py-1.5 pr-2">
                  <div class="truncate font-medium" title={row.label}>
                    {row.label}
                  </div>
                  <div class="text-[10px] text-muted-foreground tabular-nums">
                    {row.live
                      ? t("сейчас {cores}, {memory}", {
                          cores: cores(row.live.cpu_cores),
                          memory: formatBytes(row.live.memory),
                        })
                      : t("сейчас не запущена")}
                  </div>
                </td>
                {#each FIELDS as f}<td class="py-1.5 pr-2">
                    <input
                      class="h-7 w-16 rounded-md border bg-transparent px-1.5 tabular-nums disabled:opacity-40"
                      inputmode="decimal"
                      disabled={excepted}
                      placeholder={config.default[f.key] == null
                        ? t("нет")
                        : String(config.default[f.key])}
                      value={config.groups[row.key]?.[f.key] ?? ""}
                      oninput={(e) =>
                        setGroup(row.key, f.key, parse(e.currentTarget.value))}
                    />
                  </td>{/each}
                <td class="py-1.5 text-center">
                  <input
                    type="checkbox"
                    class="size-4"
                    checked={excepted}
                    onchange={() => toggleException(row.key)}
                    aria-label={t("Исключение: {name}", { name: row.label })}
                  />
                </td>
              </tr>
            {/each}
          </tbody>
        </table>
      </section>

      {#if error}<p class="text-sm text-red-400">{error}</p>{/if}
      <Dialog.Footer>
        <Button variant="ghost" onclick={() => (open = false)}
          >{t("Отмена")}</Button
        >
        <Button onclick={save} disabled={saving}
          >{saving ? t("Сохраняю…") : t("Сохранить")}</Button
        >
      </Dialog.Footer>
    {/if}
  </Dialog.Content>
</Dialog.Root>
