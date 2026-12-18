<script lang="ts">
  import { invoke } from "@tauri-apps/api/core";
  import { Checkbox } from "$lib/components/ui/checkbox/index.js";
  import { Button } from "$lib/components/ui/button/index.js";
  import { Badge } from "$lib/components/ui/badge/index.js";
  import * as NativeSelect from "$lib/components/ui/native-select/index.js";
  import {
    AppWindow,
    ChevronDown,
    ChevronRight,
    FolderSearch,
    LoaderCircle,
  } from "@lucide/svelte";
  import { formatBytes } from "$lib/utils";
  import {
    ago,
    revealInFinder,
    shortPath,
    type AppItem,
  } from "$lib/stores/disk-cleanup";
  import type { Selection } from "./selection.svelte";
  import { t, tn, locale } from "$lib/i18n";

  let {
    apps,
    loading,
    error,
    selection,
    home,
    query,
  }: {
    apps: AppItem[];
    loading: boolean;
    error: string | null;
    selection: Selection;
    home: string | undefined;
    query: string;
  } = $props();

  const STALE_DAYS = 90;
  let sort = $state<"size" | "unused" | "name">("unused");
  let onlyStale = $state(false);
  let expanded = $state<Record<string, boolean>>({});
  let icons = $state<Record<string, string | null>>({});

  const stale = (app: AppItem) =>
    !app.last_used || app.last_used < Date.now() / 1000 - STALE_DAYS * 86400;
  const known = (app: AppItem) =>
    app.leftovers.reduce((sum, l) => sum + (l.size ?? 0), 0);

  const rows = $derived.by(() => {
    const q = query.trim().toLowerCase();
    const list = apps.filter(
      (a) =>
        (!q ||
          a.name.toLowerCase().includes(q) ||
          a.bundle_id?.toLowerCase().includes(q)) &&
        (!onlyStale || stale(a)),
    );
    return list.sort((a, b) =>
      sort === "size"
        ? b.size + known(b) - (a.size + known(a))
        : sort === "name"
          ? a.name.localeCompare(b.name, locale())
          : (a.last_used ?? 0) - (b.last_used ?? 0) || b.size - a.size,
    );
  });

  // Icons are fetched in small batches for rows that have not asked yet.
  $effect(() => {
    const missing = rows
      .map((a) => a.path)
      .filter((p) => !(p in icons))
      .slice(0, 32);
    if (!missing.length) return;
    for (const p of missing) icons[p] = null;
    invoke<{ path: string; icon: string | null }[]>("get_app_icons", {
      paths: missing,
    })
      .then((list) => {
        for (const { path, icon } of list) icons[path] = icon;
      })
      .catch(() => {});
  });

  function blocked(app: AppItem) {
    if (app.system) return t("Программа Apple");
    if (app.running) return t("Сейчас запущена: сначала закройте её");
    return null;
  }

  function pick(app: AppItem, on: boolean) {
    selection.set(
      { path: app.path, size: app.size, label: app.name, app: true },
      on,
    );
    // Data the app left in the Library goes with it unless the user unticks it;
    // matches by display name only are left for the user to decide.
    for (const l of app.leftovers)
      if (l.exact || !on)
        selection.set(
          {
            path: l.path,
            size: l.size ?? 0,
            label: `${app.name}: ${l.path.split("/").pop()}`,
          },
          on,
        );
    if (on && app.leftovers.length) expanded[app.path] = true;
  }
</script>

<div class="mb-2 flex flex-wrap items-center gap-3 px-2">
  <NativeSelect.Root
    class="h-8 w-56"
    value={sort}
    onchange={(e) =>
      (sort = e.currentTarget.value as "size" | "unused" | "name")}
    aria-label={t("Сортировка программ")}
  >
    <option value="unused">{t("Сначала давно не открывавшиеся")}</option>
    <option value="size">{t("Сначала самые большие")}</option>
    <option value="name">{t("По названию")}</option>
  </NativeSelect.Root>
  <label class="flex items-center gap-2 text-sm">
    <Checkbox
      checked={onlyStale}
      onCheckedChange={(on) => (onlyStale = on === true)}
    />{t("Не открывались больше 3 месяцев")}
  </label>
  <span class="ml-auto text-xs text-muted-foreground tabular-nums"
    >{tn(rows.length, "{n} программа|{n} программы|{n} программ")} · {formatBytes(
      rows.reduce((s, a) => s + a.size, 0),
    )}</span
  >
</div>

{#if loading && !apps.length}
  <div class="flex items-center gap-2 p-6 text-sm text-muted-foreground">
    <LoaderCircle class="size-4 animate-spin" />{t("Считаю размеры программ…")}
  </div>
{:else if error}
  <p class="p-6 text-sm text-destructive">{error}</p>
{:else}
  <div class="space-y-0.5">
    {#each rows as app (app.path)}
      {@const reason = blocked(app)}
      {@const extra = known(app)}
      <div
        class="group flex min-h-12 items-center gap-3 rounded-md px-2 py-1.5 hover:bg-muted/50 {selection.has(
          app.path,
        )
          ? 'bg-primary/5'
          : ''}"
      >
        <Checkbox
          checked={selection.has(app.path)}
          disabled={!!reason}
          title={reason ?? undefined}
          onCheckedChange={(on) => pick(app, on === true)}
          aria-label={t("Выбрать {name}", { name: app.name })}
        />
        {#if icons[app.path]}<img
            src={icons[app.path]}
            alt=""
            class="size-7 shrink-0"
          />{:else}<AppWindow
            class="size-7 shrink-0 p-1 text-muted-foreground"
          />{/if}
        <div class="min-w-0 flex-1">
          <p class="flex items-center gap-2 truncate text-sm font-medium">
            <span class="truncate" title={app.path}>{app.name}</span>
            {#if app.version}<span
                class="text-xs font-normal text-muted-foreground"
                >{app.version}</span
              >{/if}
            {#if app.running}<Badge variant="secondary">{t("Запущена")}</Badge
              >{/if}
            {#if app.system}<Badge variant="outline">Apple</Badge>{/if}
          </p>
          <p class="truncate text-xs text-muted-foreground">
            {shortPath(app.path, home)}
          </p>
        </div>
        {#if app.leftovers.length}<Button
            variant="ghost"
            size="xs"
            class="text-muted-foreground"
            onclick={() => (expanded[app.path] = !expanded[app.path])}
            >{#if expanded[app.path]}<ChevronDown />{:else}<ChevronRight
              />{/if}{t("Данные {size}", {
              size: extra ? formatBytes(extra) : "",
            })}</Button
          >{/if}
        <span
          class="hidden w-36 shrink-0 text-right text-xs md:block {stale(app)
            ? 'text-[var(--chart-4)]'
            : 'text-muted-foreground'}"
          >{app.last_used
            ? t("открыта {ago}", { ago: ago(app.last_used) })
            : t("не открывалась")}</span
        >
        <span class="w-20 shrink-0 text-right text-sm font-medium tabular-nums"
          >{formatBytes(app.size)}</span
        >
        <Button
          variant="ghost"
          size="icon-xs"
          class="opacity-0 group-hover:opacity-100 focus-visible:opacity-100"
          title={t("Показать в Finder")}
          onclick={() => revealInFinder(app.path)}><FolderSearch /></Button
        >
      </div>
      {#if expanded[app.path]}
        <div class="mb-1 ml-14 space-y-0.5 border-l border-border pl-3">
          {#each app.leftovers as l (l.path)}
            <label
              class="flex items-center gap-3 rounded px-2 py-1 text-xs hover:bg-muted/50"
            >
              <Checkbox
                checked={selection.has(l.path)}
                onCheckedChange={(on) =>
                  selection.set(
                    {
                      path: l.path,
                      size: l.size ?? 0,
                      label: `${app.name}: ${l.path.split("/").pop()}`,
                    },
                    on === true,
                  )}
              />
              <span class="min-w-0 flex-1 truncate" title={l.path}
                >{shortPath(l.path, home)}</span
              >
              {#if !l.exact}<span class="text-muted-foreground"
                  >{t("совпадение по названию")}</span
                >{/if}
              <span class="w-20 text-right tabular-nums text-muted-foreground"
                >{l.size === null ? "—" : formatBytes(l.size)}</span
              >
            </label>
          {/each}
        </div>
      {/if}
    {/each}
  </div>
{/if}
