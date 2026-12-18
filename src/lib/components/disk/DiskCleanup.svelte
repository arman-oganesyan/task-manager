<script lang="ts">
  import { invoke } from "@tauri-apps/api/core";
  import * as Dialog from "$lib/components/ui/dialog/index.js";
  import * as AlertDialog from "$lib/components/ui/alert-dialog/index.js";
  import * as NativeSelect from "$lib/components/ui/native-select/index.js";
  import { Button } from "$lib/components/ui/button/index.js";
  import { Checkbox } from "$lib/components/ui/checkbox/index.js";
  import { Input } from "$lib/components/ui/input/index.js";
  import {
    AppWindow,
    ArrowLeft,
    Brush,
    Clock,
    Files,
    FolderTree,
    House,
    LoaderCircle,
    RefreshCw,
    Search,
    Square,
    Trash,
    TriangleAlert,
  } from "@lucide/svelte";
  import { formatBytes } from "$lib/utils";
  import {
    ago,
    cancelScan,
    parentOf,
    removeItems,
    scanError,
    scanProgress,
    scanVersion,
    shortPath,
    startScan,
    watchScan,
    type AppItem,
    type FileItem,
    type FolderView,
    type JunkItem,
  } from "$lib/stores/disk-cleanup";
  import FileRow from "./FileRow.svelte";
  import AppList from "./AppList.svelte";
  import { Selection } from "./selection.svelte";
  import { t, tn, locale } from "$lib/i18n";

  let {
    open = $bindable(false),
    diskTotal = 0,
    diskUsed = 0,
    diskFree = 0,
  }: {
    open?: boolean;
    diskTotal?: number;
    diskUsed?: number;
    diskFree?: number;
  } = $props();

  type Tab = "large" | "stale" | "apps" | "folders" | "junk";
  const TABS: { id: Tab; label: string; icon: typeof Files }[] = [
    { id: "large", label: t("Крупные файлы"), icon: Files },
    { id: "stale", label: t("Давно не открывались"), icon: Clock },
    { id: "apps", label: t("Программы"), icon: AppWindow },
    { id: "folders", label: t("Папки"), icon: FolderTree },
    { id: "junk", label: t("Кэши и мусор"), icon: Brush },
  ];
  const MIN_SIZES = [
    { value: 10, label: t("от 10 МБ") },
    { value: 100, label: t("от 100 МБ") },
    { value: 500, label: t("от 500 МБ") },
    { value: 1024, label: t("от 1 ГБ") },
  ];
  const PERIODS = [
    { value: 90, label: t("больше 3 месяцев") },
    { value: 180, label: t("больше полугода") },
    { value: 365, label: t("больше года") },
    { value: 730, label: t("больше 2 лет") },
  ];
  const LIMIT = 400;

  let tab = $state<Tab>("large");
  let query = $state("");
  let minSize = $state(100);
  let staleDays = $state(180);
  const selection = new Selection();

  let large = $state<FileItem[]>([]);
  let stale = $state<FileItem[]>([]);
  let junk = $state<JunkItem[]>([]);
  let folder = $state<FolderView | null>(null);
  let folderPath = $state<string | null>(null);
  let apps = $state<AppItem[]>([]);
  let appsLoading = $state(false);
  let appsError = $state<string | null>(null);
  let listError = $state<string | null>(null);
  let trash = $state<number | null | undefined>(undefined);
  let emptying = $state(false);

  let confirm = $state<"trash" | "delete" | null>(null);
  let working = $state(false);
  let report = $state<{
    ok: number;
    freed: number;
    errors: string[];
    permanent: boolean;
  } | null>(null);

  const progress = $derived($scanProgress);
  const home = $derived(progress?.home);
  const scanned = $derived(!!progress?.finished_at);
  const needsScan = $derived(tab !== "apps");

  const refreshTrash = () =>
    invoke<number | null>("trash_size")
      .then((size) => (trash = size))
      .catch(() => (trash = null));

  // First open: listen for scan events, then scan once if nothing is cached.
  $effect(() => {
    if (!open) return;
    void watchScan().then(() => {
      const p = $scanProgress;
      // Cheap after the first time: only folders changed since are re-read.
      if (p && !p.running) void startScan();
    });
    void refreshTrash();
  });

  // Free the scan's memory in the backend once the window is closed.
  let wasOpen = false;
  $effect(() => {
    if (open) wasOpen = true;
    else if (wasOpen) {
      wasOpen = false;
      void invoke("disk_release");
    }
  });

  async function loadApps() {
    appsLoading = true;
    appsError = null;
    try {
      apps = await invoke<AppItem[]>("list_applications");
    } catch (e) {
      appsError = String(e);
    } finally {
      appsLoading = false;
    }
  }
  $effect(() => {
    if (open && tab === "apps" && !apps.length && !appsLoading && !appsError)
      void loadApps();
  });

  // Reload the visible list whenever the scan, the tab or its filters change.
  $effect(() => {
    void $scanVersion;
    if (!open || !scanned || tab === "apps") return;
    const current = tab;
    const days = staleDays;
    const path = folderPath;
    listError = null;
    const load = async () => {
      if (current === "large")
        large = await invoke<FileItem[]>("disk_largest_files", { limit: 3000 });
      else if (current === "stale")
        stale = await invoke<FileItem[]>("disk_stale_files", {
          days,
          limit: 3000,
        });
      else if (current === "junk") junk = await invoke<JunkItem[]>("disk_junk");
      else folder = await invoke<FolderView>("disk_folder", { path });
    };
    load().catch((e) => (listError = String(e)));
  });

  const matches = (f: { name: string; path: string }) => {
    const q = query.trim().toLowerCase();
    return !q || f.path.toLowerCase().includes(q);
  };
  const filtered = (list: FileItem[]) =>
    list.filter((f) => f.size >= minSize * 1024 * 1024 && matches(f));
  const largeRows = $derived(filtered(large));
  const staleRows = $derived(filtered(stale));
  const junkGroups = $derived.by(() => {
    const groups = new Map<string, JunkItem[]>();
    for (const item of junk.filter(matches)) {
      if (!groups.has(item.category)) groups.set(item.category, []);
      groups.get(item.category)!.push(item);
    }
    for (const list of groups.values()) list.sort((a, b) => b.size - a.size);
    return [...groups.entries()];
  });

  function pickAll(
    list: { path: string; size: number; name: string }[],
    on: boolean,
  ) {
    for (const f of list)
      selection.set({ path: f.path, size: f.size, label: f.name }, on);
  }
  const allPicked = (list: { path: string }[]) =>
    list.length > 0 && list.every((f) => selection.has(f.path));

  async function run(permanent: boolean) {
    working = true;
    const paths = [...selection.items.keys()];
    try {
      const outcomes = await removeItems(paths, permanent);
      const done = outcomes.filter((o) => o.ok);
      const failed = outcomes.filter((o) => !o.ok);
      selection.drop(done.map((o) => o.path));
      const gone = new Set(done.map((o) => o.path));
      const under = (p: string) =>
        gone.has(p) || [...gone].some((g) => p.startsWith(g + "/"));
      apps = apps
        .filter((a) => !gone.has(a.path))
        .map((a) => ({
          ...a,
          leftovers: a.leftovers.filter((l) => !gone.has(l.path)),
        }));
      large = large.filter((f) => !under(f.path));
      stale = stale.filter((f) => !under(f.path));
      junk = junk.filter((j) => !under(j.path));
      report = {
        ok: done.length,
        freed: done.reduce((s, o) => s + o.freed, 0),
        errors: failed.map((o) => `${shortPath(o.path, home)}: ${o.error}`),
        permanent,
      };
      scanVersion.update((v) => v + 1);
      void refreshTrash();
    } catch (e) {
      report = { ok: 0, freed: 0, errors: [String(e)], permanent };
    } finally {
      working = false;
      confirm = null;
    }
  }

  async function emptyTrash() {
    emptying = true;
    try {
      await invoke("empty_trash");
      report = null;
      await refreshTrash();
    } catch (e) {
      report = { ok: 0, freed: 0, errors: [String(e)], permanent: true };
    } finally {
      emptying = false;
    }
  }

  const usedShare = $derived(diskTotal > 0 ? (diskUsed / diskTotal) * 100 : 0);
  const homeShare = $derived(
    diskTotal > 0 && progress?.total ? (progress.total / diskTotal) * 100 : 0,
  );
</script>

<Dialog.Root bind:open>
  <Dialog.Content
    class="flex h-[88vh] max-h-[900px] flex-col gap-0 overflow-hidden p-0 sm:max-w-[min(1120px,94vw)]"
  >
    <Dialog.Header class="gap-3 border-b border-border px-6 pt-5 pb-4 pr-14">
      <Dialog.Title class="text-lg">{t("Место на диске")}</Dialog.Title>
      <Dialog.Description
        >{t(
          "Крупные и забытые файлы, программы и кэши. Выберите лишнее и переместите в корзину или удалите навсегда.",
        )}</Dialog.Description
      >
      <div class="grid gap-4 md:grid-cols-[1fr_auto] md:items-end">
        <div class="space-y-1.5">
          <div class="flex items-baseline gap-2 text-sm tabular-nums">
            <span class="text-xl font-semibold">{formatBytes(diskFree)}</span
            ><span class="text-muted-foreground"
              >{t("свободно из {size}", { size: formatBytes(diskTotal) })}</span
            >
            {#if progress?.total}<span
                class="ml-auto text-xs text-muted-foreground"
                >{t("домашняя папка {size}", {
                  size: formatBytes(progress.total),
                })}</span
              >{/if}
          </div>
          <div class="relative h-2 overflow-hidden rounded-full bg-muted">
            <div
              class="absolute inset-y-0 left-0 bg-[var(--chart-4)]/40"
              style="width:{usedShare}%"
            ></div>
            <div
              class="absolute inset-y-0 left-0 bg-[var(--chart-4)]"
              style="width:{homeShare}%"
            ></div>
          </div>
          <p class="text-xs text-muted-foreground">
            {#if progress?.running}
              <LoaderCircle
                class="mr-1 inline size-3 animate-spin"
              />{#if progress.phase === "full"}{t(
                  "Сканирую домашнюю папку целиком: {count} файлов, {size}",
                  {
                    count: progress.files.toLocaleString(locale()),
                    size: formatBytes(progress.bytes),
                  },
                )}{progress.current
                  ? ` · ~/${progress.current}`
                  : ""}{:else if progress.phase === "update"}{t(
                  "Перечитываю изменённые папки: {count}",
                  { count: progress.changed.toLocaleString(locale()) },
                )}{:else if progress.phase === "changes"}{t(
                  "Узнаю у macOS, что изменилось с прошлого раза",
                )}{:else}{t("Открываю сохранённый анализ")}{/if}
            {:else if progress?.finished_at}
              {t("Данные на {date}", {
                date: new Date(progress.finished_at * 1000).toLocaleString(
                  locale(),
                  { dateStyle: "short", timeStyle: "short" },
                ),
              })}{progress.last === "updated"
                ? progress.changed
                  ? t(", дообновлено {count} изменённых папок", {
                      count: progress.changed.toLocaleString(locale()),
                    })
                  : t(", изменений с прошлого раза нет")
                : ""}{t(
                ". Яркая часть полосы: домашняя папка, бледная: система и остальное.",
              )}
            {:else}
              {t("Домашняя папка ещё не просканирована.")}
            {/if}
          </p>
        </div>
        <div class="flex flex-wrap items-center gap-2">
          <span class="text-xs text-muted-foreground tabular-nums"
            >{t("Корзина: {size}", {
              size:
                trash === undefined
                  ? "…"
                  : trash === null
                    ? t("размер скрыт macOS")
                    : formatBytes(trash),
            })}</span
          >
          <Button
            variant="outline"
            size="sm"
            disabled={emptying || trash === 0}
            onclick={emptyTrash}
            >{#if emptying}<LoaderCircle class="animate-spin" />{:else}<Trash
              />{/if}{t("Очистить корзину")}</Button
          >
          {#if progress?.running}<Button
              variant="outline"
              size="sm"
              onclick={cancelScan}><Square />{t("Остановить")}</Button
            >{:else}<Button
              variant="outline"
              size="sm"
              title={t("Перечитать только папки, изменённые с прошлого раза")}
              onclick={() => startScan()}><RefreshCw />{t("Обновить")}</Button
            >{#if scanned}<Button
                variant="ghost"
                size="sm"
                title={t("Пройти всю домашнюю папку заново, около минуты")}
                onclick={() => startScan(true)}
                >{t("Сканировать заново")}</Button
              >{/if}{/if}
        </div>
      </div>
    </Dialog.Header>

    <div
      class="flex flex-wrap items-center gap-1 border-b border-border px-4 py-2"
      role="tablist"
    >
      {#each TABS as item (item.id)}
        <Button
          role="tab"
          aria-selected={tab === item.id}
          variant={tab === item.id ? "secondary" : "ghost"}
          size="sm"
          onclick={() => (tab = item.id)}><item.icon />{item.label}</Button
        >
      {/each}
      <div class="relative ml-auto w-56">
        <Search
          class="pointer-events-none absolute top-1/2 left-2.5 size-3.5 -translate-y-1/2 text-muted-foreground"
        />
        <Input
          class="h-8 pl-8"
          placeholder={t("Поиск по имени и пути")}
          bind:value={query}
        />
      </div>
    </div>

    <div class="min-h-0 flex-1 overflow-y-auto px-4 py-3">
      {#if needsScan && !scanned}
        <div
          class="flex h-full flex-col items-center justify-center gap-3 text-center text-sm text-muted-foreground"
        >
          {#if progress?.running}
            <LoaderCircle class="size-6 animate-spin" />
            <p>
              {t(
                "Ищу, что занимает место. Первое сканирование большой домашней папки занимает около минуты, дальше результат сохраняется и дообновляется за секунды.",
              )}
            </p>
            <p class="text-xs">
              {t(
                "macOS может спросить доступ к папкам «Документы», «Рабочий стол» и «Загрузки»: разрешите, иначе их файлы не попадут в список.",
              )}
            </p>
          {:else}
            <p>{$scanError ?? t("Сканирование ещё не запускалось.")}</p>
            <Button onclick={() => startScan()}
              ><RefreshCw />{t("Сканировать")}</Button
            >
          {/if}
        </div>
      {:else if listError}
        <p class="p-6 text-sm text-destructive">{listError}</p>
      {:else if tab === "large" || tab === "stale"}
        {@const rows = tab === "large" ? largeRows : staleRows}
        <div class="mb-2 flex flex-wrap items-center gap-3 px-2">
          <Checkbox
            checked={allPicked(rows.slice(0, LIMIT))}
            onCheckedChange={(on) => pickAll(rows.slice(0, LIMIT), on === true)}
            aria-label={t("Выбрать все в списке")}
          />
          {#if tab === "stale"}
            <NativeSelect.Root
              class="h-8 w-48"
              value={String(staleDays)}
              onchange={(e) => (staleDays = Number(e.currentTarget.value))}
              aria-label={t("Сколько не открывались")}
            >
              {#each PERIODS as p}<option value={String(p.value)}
                  >{p.label}</option
                >{/each}
            </NativeSelect.Root>
          {/if}
          <NativeSelect.Root
            class="h-8 w-32"
            value={String(minSize)}
            onchange={(e) => (minSize = Number(e.currentTarget.value))}
            aria-label={t("Минимальный размер")}
          >
            {#each MIN_SIZES as s}<option value={String(s.value)}
                >{s.label}</option
              >{/each}
          </NativeSelect.Root>
          <span class="ml-auto text-xs text-muted-foreground tabular-nums"
            >{tn(rows.length, "{n} файл|{n} файла|{n} файлов")} · {formatBytes(
              rows.reduce((s, f) => s + f.size, 0),
            )}{rows.length > LIMIT
              ? t(" · показаны первые {count}", { count: LIMIT })
              : ""}</span
          >
        </div>
        {#if !rows.length}
          <p class="p-6 text-center text-sm text-muted-foreground">
            {tab === "stale"
              ? t("Нет больших файлов, которые давно не открывались.")
              : t("Ничего не найдено.")}
          </p>
        {/if}
        <div class="space-y-0.5">
          {#each rows.slice(0, LIMIT) as f (f.path)}
            <FileRow
              path={f.path}
              name={f.name}
              detail={shortPath(parentOf(f.path), home)}
              size={f.size}
              meta={tab === "stale"
                ? t("открыт {ago}", { ago: ago(f.used) })
                : t("изменён {ago}", { ago: ago(f.modified) })}
              checked={selection.has(f.path)}
              onCheck={(on) =>
                selection.set(
                  { path: f.path, size: f.size, label: f.name },
                  on,
                )}
            />
          {/each}
        </div>
      {:else if tab === "apps"}
        <AppList
          {apps}
          loading={appsLoading}
          error={appsError}
          {selection}
          {home}
          {query}
        />
      {:else if tab === "folders" && folder}
        <div class="mb-2 flex items-center gap-2 px-2">
          <Button
            variant="ghost"
            size="icon-sm"
            disabled={!folder.parent}
            aria-label={t("Наверх")}
            onclick={() => (folderPath = folder?.parent ?? null)}
            ><ArrowLeft /></Button
          >
          <Button
            variant="ghost"
            size="icon-sm"
            aria-label={t("Домашняя папка")}
            onclick={() => (folderPath = null)}><House /></Button
          >
          <p
            class="min-w-0 flex-1 truncate text-sm font-medium"
            title={folder.path}
          >
            {shortPath(folder.path, home)}
          </p>
          <span class="text-sm tabular-nums text-muted-foreground"
            >{formatBytes(folder.size)}</span
          >
        </div>
        <div class="space-y-0.5">
          {#each folder.folders.filter(matches) as d (d.path)}
            <FileRow
              path={d.path}
              name={d.name}
              size={d.size}
              folder
              share={folder.size ? d.size / folder.size : null}
              checked={selection.has(d.path)}
              onCheck={(on) =>
                selection.set(
                  { path: d.path, size: d.size, label: d.name },
                  on,
                )}
              onOpen={d.has_children ? () => (folderPath = d.path) : undefined}
            />
          {/each}
          {#each folder.files.filter(matches) as f (f.path)}
            <FileRow
              path={f.path}
              name={f.name}
              size={f.size}
              share={folder.size ? f.size / folder.size : null}
              meta={t("изменён {ago}", { ago: ago(f.modified) })}
              checked={selection.has(f.path)}
              onCheck={(on) =>
                selection.set(
                  { path: f.path, size: f.size, label: f.name },
                  on,
                )}
            />
          {/each}
          {#if folder.other > 0}
            <div
              class="flex items-center gap-3 px-2 py-2 text-xs text-muted-foreground"
            >
              <span class="w-4"></span><span class="flex-1"
                >{t("Мелкие файлы и папки")}</span
              ><span class="w-20 text-right tabular-nums"
                >{formatBytes(folder.other)}</span
              ><span class="w-6"></span>
            </div>
          {/if}
        </div>
      {:else if tab === "junk"}
        {#if !junkGroups.length}
          <p class="p-6 text-center text-sm text-muted-foreground">
            {t("Кэшей и папок сборки заметного размера не нашлось.")}
          </p>
        {/if}
        {#each junkGroups as [category, items] (category)}
          <section class="mb-4">
            <div class="mb-1 flex items-center gap-3 px-2">
              <Checkbox
                checked={allPicked(items)}
                onCheckedChange={(on) => pickAll(items, on === true)}
                aria-label={t("Выбрать всё: {category}", { category })}
              />
              <h3 class="text-sm font-semibold">{category}</h3>
              <span class="ml-auto text-xs text-muted-foreground tabular-nums"
                >{formatBytes(items.reduce((s, i) => s + i.size, 0))}</span
              >
            </div>
            <div class="space-y-0.5">
              {#each items as item (item.path)}
                <FileRow
                  path={item.path}
                  name={item.name}
                  detail={item.note}
                  size={item.size}
                  folder
                  checked={selection.has(item.path)}
                  onCheck={(on) =>
                    selection.set(
                      { path: item.path, size: item.size, label: item.name },
                      on,
                    )}
                />
              {/each}
            </div>
          </section>
        {/each}
      {/if}
    </div>

    {#if report}
      <div
        class="border-t border-border px-6 py-2 text-xs {report.errors.length
          ? 'bg-destructive/5'
          : 'bg-muted/40'}"
      >
        {#if report.ok}<p>
            {report.permanent
              ? t("Удалено навсегда: {count}, {size}.", {
                  count: report.ok,
                  size: formatBytes(report.freed),
                })
              : t("Перемещено в корзину: {count}, {size}.", {
                  count: report.ok,
                  size: formatBytes(report.freed),
                })}{report.permanent
              ? ""
              : t(" Место освободится после очистки корзины.")}
          </p>{/if}
        {#each report.errors.slice(0, 4) as e}<p class="text-destructive">
            <TriangleAlert class="mr-1 inline size-3" />{e}
          </p>{/each}
        {#if report.errors.length > 4}<p class="text-destructive">
            {t("И ещё {count} ошибок.", { count: report.errors.length - 4 })}
          </p>{/if}
      </div>
    {/if}

    <div
      class="flex flex-wrap items-center gap-2 border-t border-border px-6 py-3"
    >
      <span class="text-sm tabular-nums"
        >{selection.count
          ? t("Выбрано: {count} · {size}", {
              count: selection.count,
              size: formatBytes(selection.size),
            })
          : t("Ничего не выбрано")}</span
      >
      {#if selection.count}<Button
          variant="ghost"
          size="sm"
          onclick={() => selection.clear()}>{t("Снять выбор")}</Button
        >{/if}
      <div class="ml-auto flex gap-2">
        <Button
          variant="destructive"
          size="sm"
          disabled={!selection.count || working || selection.hasApps}
          title={selection.hasApps
            ? t("Программы удаляются только через корзину")
            : undefined}
          onclick={() => (confirm = "delete")}>{t("Удалить навсегда")}</Button
        >
        <Button
          size="sm"
          disabled={!selection.count || working}
          onclick={() => (confirm = "trash")}><Trash />{t("В корзину")}</Button
        >
      </div>
    </div>
  </Dialog.Content>
</Dialog.Root>

<AlertDialog.Root
  open={confirm !== null}
  onOpenChange={(value) => {
    if (!value && !working) confirm = null;
  }}
>
  <AlertDialog.Content>
    <AlertDialog.Header>
      <AlertDialog.Title
        >{confirm === "delete"
          ? t("Удалить навсегда {count} шт.?", { count: selection.count })
          : t("Переместить в корзину {count} шт.?", {
              count: selection.count,
            })}</AlertDialog.Title
      >
      <AlertDialog.Description>
        {formatBytes(selection.size)}.
        {confirm === "delete"
          ? t("Файлы будут стёрты сразу, восстановить их не получится.")
          : t(
              "Их можно вернуть из корзины, пока она не очищена. Место освободится после очистки корзины.",
            )}
      </AlertDialog.Description>
    </AlertDialog.Header>
    <ul
      class="max-h-48 space-y-0.5 overflow-y-auto rounded-md border border-border p-2 text-xs"
    >
      {#each [...selection.items.values()].slice(0, 50) as item (item.path)}
        <li class="flex gap-2">
          <span class="min-w-0 flex-1 truncate" title={item.path}
            >{shortPath(item.path, home)}</span
          ><span class="tabular-nums text-muted-foreground"
            >{formatBytes(item.size)}</span
          >
        </li>
      {/each}
      {#if selection.count > 50}<li class="text-muted-foreground">
          {t("и ещё {count}", { count: selection.count - 50 })}
        </li>{/if}
    </ul>
    <AlertDialog.Footer>
      <AlertDialog.Cancel disabled={working}>{t("Отмена")}</AlertDialog.Cancel>
      <Button
        variant={confirm === "delete" ? "destructive" : "default"}
        disabled={working}
        onclick={() => run(confirm === "delete")}
        >{#if working}<LoaderCircle class="animate-spin" />{/if}{confirm ===
        "delete"
          ? t("Удалить навсегда")
          : t("В корзину")}</Button
      >
    </AlertDialog.Footer>
  </AlertDialog.Content>
</AlertDialog.Root>
