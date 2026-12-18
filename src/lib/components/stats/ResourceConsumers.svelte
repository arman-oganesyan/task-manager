<script lang="ts">
  import { invoke } from "@tauri-apps/api/core";
  import { t, locale } from "$lib/i18n";
  import { onDestroy } from "svelte";
  import ProcessIcon from "$lib/components/process/ProcessIcon.svelte";
  import ProcessActivity from "$lib/components/process/ProcessActivity.svelte";
  import { ArrowLeft, ChevronRight } from "@lucide/svelte";
  import { formatBytes } from "$lib/utils";
  import {
    describeProcess,
    ownerLine,
  } from "$lib/utils/process-descriptions.js";

  type Kind = "cpu" | "memory" | "gpu" | "network";
  type Consumer = {
    pid: number;
    start_time: number;
    name: string;
    command: string;
    user: string;
    owner: string;
    owner_kind: string;
    value: number;
    secondary: number | null;
    transit: boolean;
  };
  type Reply = { captured_at: number; items: Consumer[]; note: string | null };

  let {
    kind,
    open,
    isFrozen = false,
    memoryTotal = 0,
  }: {
    kind: Kind;
    open: boolean;
    isFrozen?: boolean;
    memoryTotal?: number;
  } = $props();

  const TITLES: Record<Kind, string> = {
    cpu: t("Что сейчас загружает процессор"),
    memory: t("Что занимает память"),
    gpu: t("Что сейчас загружает видеокарту"),
    network: t("Что сейчас использует сеть"),
  };
  const HINTS: Record<Kind, string> = {
    cpu: t("100% означает одно полностью занятое ядро."),
    memory: t("Физическая память каждого процесса."),
    gpu: t("Доля времени, которое видеокарта работала на процесс."),
    network: t(
      "Скорость обмена с интернетом и локальной сетью по процессам. Обмен программ между собой внутри компьютера сюда не входит.",
    ),
  };
  // Network and GPU rates need two samples, so they refresh a bit slower.
  const PERIOD: Record<Kind, number> = {
    cpu: 2000,
    memory: 3000,
    gpu: 2500,
    network: 2500,
  };

  let items = $state<Consumer[]>([]);
  let note = $state<string | null>(null);
  let error = $state("");
  let updatedAt = $state(0);
  let timer: ReturnType<typeof setTimeout> | undefined;
  let generation = 0;
  /** The process the user opened from the list; the list pauses meanwhile. */
  let focused = $state<Consumer | null>(null);

  $effect(() => {
    if (!open) focused = null;
  });

  async function load(current: number) {
    try {
      const reply = await invoke<Reply>("resource_consumers", { kind });
      if (current !== generation) return;
      items = reply.items;
      note = reply.note;
      updatedAt = reply.captured_at;
      error = "";
    } catch (e) {
      if (current !== generation) return;
      error = String(e);
    } finally {
      if (current === generation)
        timer = setTimeout(() => load(current), PERIOD[kind]);
    }
  }

  $effect(() => {
    const active = open && !isFrozen && !focused;
    const current = ++generation;
    clearTimeout(timer);
    if (active) load(current);
    return () => {
      generation++;
      clearTimeout(timer);
    };
  });
  onDestroy(() => clearTimeout(timer));

  const rate = (v: number) => t("{value}/с", { value: formatBytes(v) });
  function primary(item: Consumer) {
    if (kind === "memory") return formatBytes(item.value);
    if (kind === "network")
      return `↓ ${rate(item.value)} · ↑ ${rate(item.secondary ?? 0)}`;
    if (kind === "gpu") return `${item.value.toFixed(1)}%`;
    return `${item.value.toFixed(item.value < 10 ? 1 : 0)}%`;
  }
  function weight(item: Consumer) {
    return item.value + (item.secondary ?? 0);
  }
  const direct = $derived(items.filter((i) => !i.transit));
  // VPNs and local proxies carry other programs' traffic, already counted in
  // those programs' rows: listed apart and never ranked against them.
  const transit = $derived(items.filter((i) => i.transit));
  const top = $derived(Math.max(1, ...direct.map(weight)));
  const transitTop = $derived(Math.max(1, ...transit.map(weight)));
  const shown = $derived(
    kind === "memory" ? direct.slice(0, 25) : direct.slice(0, 20),
  );
</script>

{#snippet row(item: Consumer, scale: number)}{@const owner = ownerLine(item)}
  <li class="relative overflow-hidden rounded-md">
    <button
      class="group relative block w-full rounded-md px-2 py-1.5 text-left hover:bg-muted/60 focus-visible:outline-2 focus-visible:outline-ring"
      title={`${item.command || item.name}\n${t("Нажмите, чтобы посмотреть, что делает процесс")}`}
      onclick={() => (focused = item)}
    >
      <div
        class="absolute inset-y-0 left-0 bg-primary/10"
        style={`width:${Math.max(2, (weight(item) / scale) * 100)}%`}
        aria-hidden="true"
      ></div>
      <div class="relative flex items-start gap-2">
        <ProcessIcon
          pid={item.pid}
          startTime={item.start_time || undefined}
          process={item}
          size={20}
        />
        <div class="min-w-0 flex-1">
          <div class="flex items-baseline justify-between gap-2">
            <span class="truncate text-sm font-medium">{item.name}</span>
            <span
              class="shrink-0 text-xs font-medium tabular-nums whitespace-nowrap"
              >{primary(item)}{#if kind === "memory" && memoryTotal > 0}<span
                  class="ml-1 text-muted-foreground"
                  >{((item.value / memoryTotal) * 100).toFixed(1)}%</span
                >{/if}</span
            >
          </div>
          <p class="text-xs leading-snug text-muted-foreground">
            {describeProcess(item)}
          </p>
          <p class="text-[11px] leading-snug text-muted-foreground/80">
            PID {item.pid}{owner ? ` · ${owner}` : ""}
          </p>
        </div>
        <ChevronRight
          class="mt-1 size-4 shrink-0 text-muted-foreground opacity-0 transition-opacity group-hover:opacity-100"
        />
      </div></button
    >
  </li>{/snippet}

{#if focused}{@const item = focused}{@const owner = ownerLine(item)}
  <section
    class="space-y-3"
    aria-label={t("Процесс {name}", { name: item.name })}
  >
    <button
      class="flex items-center gap-1 text-xs text-muted-foreground hover:text-foreground"
      onclick={() => (focused = null)}
      ><ArrowLeft class="size-3.5" />{TITLES[kind]}</button
    >
    <div class="flex items-start gap-3">
      <ProcessIcon
        pid={item.pid}
        startTime={item.start_time || undefined}
        process={item}
        size={32}
      />
      <div class="min-w-0 flex-1">
        <div class="flex items-baseline justify-between gap-2">
          <h3 class="truncate text-base font-semibold">{item.name}</h3>
          <span class="shrink-0 text-xs text-muted-foreground tabular-nums"
            >{t("{value} на момент клика", { value: primary(item) })}</span
          >
        </div>
        <p class="text-xs text-muted-foreground">{describeProcess(item)}</p>
        <p class="text-[11px] text-muted-foreground/80">
          PID {item.pid}{owner ? ` · ${owner}` : ""}
        </p>
        {#if item.command}<p
            class="mt-1 line-clamp-2 break-all font-mono text-[11px] text-muted-foreground"
            title={item.command}
            data-selectable
          >
            {item.command}
          </p>{/if}
      </div>
    </div>
    <ProcessActivity
      pid={item.pid}
      startTime={item.start_time}
      name={item.name}
      active={open}
    />
  </section>{:else}<section class="space-y-3" aria-label={TITLES[kind]}>
    <div>
      <h3 class="text-sm font-semibold">{TITLES[kind]}</h3>
      <p class="text-xs text-muted-foreground">{HINTS[kind]}</p>
    </div>
    {#if error}<p
        class="rounded-lg border border-destructive/40 p-3 text-sm text-destructive"
      >
        {t("Не удалось получить список: {error}", { error })}
      </p>{:else if !updatedAt}<p class="py-4 text-sm text-muted-foreground">
        {isFrozen ? t("Мониторинг на паузе.") : t("Замеряю…")}
      </p>{:else if !shown.length}<p
        class="rounded-lg border border-dashed border-border p-4 text-sm text-muted-foreground"
      >
        {note ?? t("Сейчас этот ресурс почти никто не использует.")}
      </p>{:else}<ol class="space-y-1">
        {#each shown as item (item.pid)}{@render row(item, top)}{/each}
      </ol>{/if}
    {#if transit.length && !error}<div class="space-y-1 pt-1">
        <h4 class="text-xs font-semibold">{t("Транзит: VPN и прокси")}</h4>
        <p class="text-[11px] text-muted-foreground">
          {t(
            "Здесь трафик других программ, который идёт через VPN. Он уже учтён в строках этих программ выше, поэтому в общий список не входит.",
          )}
        </p>
        <ol class="space-y-1 opacity-80">
          {#each transit as item (item.pid)}{@render row(
              item,
              transitTop,
            )}{/each}
        </ol>
      </div>{/if}
    {#if updatedAt}<p class="text-[11px] text-muted-foreground">
        {isFrozen
          ? t("Пауза: список не обновляется.")
          : t(
              "Обновлено в {time}. Нажмите на процесс, чтобы узнать, что он делает.",
              { time: new Date(updatedAt).toLocaleTimeString(locale()) },
            )}
      </p>{/if}
  </section>{/if}
