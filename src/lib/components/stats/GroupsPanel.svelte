<script lang="ts">
  import * as Card from "$lib/components/ui/card/index.js";
  import { t, locale } from "$lib/i18n";
  import { Badge } from "$lib/components/ui/badge/index.js";
  import { Users } from "@lucide/svelte";
  import type {
    CpuLimits,
    ProcessGroup,
    ProcessGroupKind,
    ResourceSample,
    GroupLimitStatus,
  } from "$lib/types";
  import { formatBytes } from "$lib/utils";
  import { RESOURCE_WINDOW_MS } from "$lib/utils/resource-history.js";
  import { cores, coreLoadTone, toneClass } from "$lib/utils/cores.js";
  import CollapseToggle from "$lib/components/CollapseToggle.svelte";
  import LimitsDialog from "./LimitsDialog.svelte";
  import { Gauge } from "@lucide/svelte";

  let {
    groups = [],
    history = [],
    limits = null,
    isFrozen = false,
    unavailable = false,
    open = true,
    onToggle = () => {},
    limitStatus = {},
    memoryTotal = 0,
  }: {
    limitStatus?: Record<string, GroupLimitStatus>;
    memoryTotal?: number;
    open?: boolean;
    onToggle?: () => void;
    groups: ProcessGroup[];
    history: ResourceSample[];
    limits: CpuLimits | null;
    isFrozen?: boolean;
    unavailable?: boolean;
  } = $props();

  const CHART_SERIES = 6;
  const LIST_ROWS = 8;
  const W = 1000;
  const H = 160;
  const PALETTE = [
    "var(--chart-1)",
    "var(--chart-2)",
    "var(--chart-3)",
    "var(--chart-4)",
    "var(--chart-5)",
    "#f5c2e7",
  ];
  const OTHER = "__other";
  const OTHER_COLOR =
    "color-mix(in oklab, var(--muted-foreground) 45%, transparent)";

  const KIND: Record<ProcessGroupKind, string> = {
    agent: t("агент"),
    script: t("скрипт"),
    app: t("программа"),
    system: t("система"),
  };

  const total = $derived(limits?.total_cores ?? 0);
  // Series are the groups busy right now; a group that went quiet drops out of
  // the legend but its past load still sits inside "Остальное".
  const series = $derived(
    groups
      .filter((g) => g.cpu_cores >= 0.05)
      .slice(0, CHART_SERIES)
      .map((g, i) => ({ key: g.key, label: g.label, color: PALETTE[i] })),
  );
  const colorOf = $derived(
    new Map(series.map((s) => [s.key, s.color] as const)),
  );

  /** Agents and scripts are what owner-guard holds to the limit. */
  const ownLoad = $derived(
    groups
      .filter((g) => g.kind === "agent" || g.kind === "script")
      .reduce((sum, g) => sum + g.cpu_cores, 0),
  );
  const allLoad = $derived(groups.reduce((sum, g) => sum + g.cpu_cores, 0));

  type Point = { t: number; layers: number[] } | null;
  const end = $derived(history.at(-1)?.timestamp ?? 0);
  const points = $derived<Point[]>(
    history
      .filter((s) => s.timestamp >= end - RESOURCE_WINDOW_MS)
      .map((s) => {
        if (s.cpu == null || !total) return null;
        const busy = (s.cpu / 100) * total;
        const own = series.map((x) => s.groups?.[x.key] ?? 0);
        const rest = Math.max(0, busy - own.reduce((a, b) => a + b, 0));
        return { t: s.timestamp, layers: [...own, rest] };
      }),
  );

  const x = (t: number) =>
    ((t - (end - RESOURCE_WINDOW_MS)) / RESOURCE_WINDOW_MS) * W;
  const y = (v: number) => H - (Math.min(v, total) / (total || 1)) * H;

  /** Consecutive readings only: pauses and missed reads stay disconnected. */
  const runs = $derived.by(() => {
    const out: { t: number; layers: number[] }[][] = [];
    let run: { t: number; layers: number[] }[] = [];
    for (const p of points) {
      if (p) run.push(p);
      else if (run.length) {
        out.push(run);
        run = [];
      }
    }
    if (run.length) out.push(run);
    return out.filter((r) => r.length > 1);
  });

  const layerCount = $derived(series.length + 1);
  const areas = $derived(
    runs.flatMap((run) => {
      const base = run.map(() => 0);
      return Array.from({ length: layerCount }, (_, layer) => {
        const lower = [...base];
        run.forEach((p, i) => (base[i] += p.layers[layer]));
        const upper = run.map((p, i) => `${x(p.t)},${y(base[i])}`);
        const back = run.map((p, i) => `${x(p.t)},${y(lower[i])}`).reverse();
        return {
          layer,
          d: `M${upper.join("L")}L${back.join("L")}Z`,
          color: layer < series.length ? series[layer].color : OTHER_COLOR,
        };
      });
    }),
  );

  const marks = $derived(
    limits
      ? [
          {
            value: limits.shared_cores,
            label: t("{cores} - если идут другие сессии", {
              cores: cores(limits.shared_cores),
            }),
            cls: "text-amber-400 border-amber-400/70",
          },
          {
            value: limits.max_cores,
            label:
              limits.source === "owner-guard"
                ? t("{cores} - лимит owner-guard", {
                    cores: cores(limits.max_cores),
                  })
                : t("{cores} - лимит", { cores: cores(limits.max_cores) }),
            cls: "text-red-400 border-red-400/70",
          },
        ]
      : [],
  );

  let limitsOpen = $state(false);
  const throttledCount = $derived(
    Object.values(limitStatus).filter((s) => s.throttled).length,
  );
  let hover = $state<number | null>(null);
  const hovered = $derived(hover === null ? null : points[hover]);
  function move(event: PointerEvent) {
    const el = event.currentTarget as HTMLElement;
    const rect = el.getBoundingClientRect();
    const t =
      end -
      RESOURCE_WINDOW_MS +
      ((event.clientX - rect.left) / rect.width) * RESOURCE_WINDOW_MS;
    let best: number | null = null;
    points.forEach((p, i) => {
      if (!p) return;
      if (
        best === null ||
        Math.abs(p.t - t) < Math.abs((points[best] as { t: number }).t - t)
      )
        best = i;
    });
    hover = best;
  }
  const time = (t: number) =>
    new Date(t).toLocaleTimeString(locale(), {
      hour: "2-digit",
      minute: "2-digit",
      second: "2-digit",
    });
  const caption = $derived(
    isFrozen
      ? t("Пауза")
      : unavailable
        ? t("Нет новых данных")
        : runs.length
          ? t("последние 2 мин · шкала 0-{total} ядер", { total })
          : t("Собираю историю…"),
  );
</script>

<Card.Root size="sm" class={open ? "gap-3" : "gap-0"}>
  <Card.Header class="grid-cols-[1fr_auto] items-center gap-2">
    <Card.Title
      class="flex min-w-0 items-center gap-2 text-sm font-medium text-muted-foreground"
      ><CollapseToggle
        {open}
        label={t("кто занимает процессор")}
        {onToggle}
      /><Badge
        variant="secondary"
        class="size-5 rounded-md border-0 p-0 bg-primary/10 text-primary [&>svg]:size-3!"
        style="--primary:var(--chart-4)"
        aria-hidden="true"><Users /></Badge
      >{t("Кто занимает процессор")}{#if !open && groups[0]}<span
          class="truncate text-xs font-normal"
          >{t("· больше всех: {name}, {cores}", {
            name: groups[0].label,
            cores: cores(groups[0].cpu_cores),
          })}</span
        >{/if}</Card.Title
    >
    {#if limits}<div class="flex items-center gap-4 text-xs tabular-nums">
        {#if throttledCount}<span class="text-amber-400"
            >{t("притормаживается групп: {count}", {
              count: throttledCount,
            })}</span
          >{/if}
        <span class="text-muted-foreground"
          >{t("Агенты и скрипты:")}
          <b class={toneClass(coreLoadTone(ownLoad, limits))}
            >{cores(ownLoad)}</b
          >
          {t("из {total}", { total: cores(limits.max_cores) })}</span
        ><span class="text-muted-foreground"
          >{t("Всего занято:")}
          <b class="text-foreground">{cores(allLoad)}</b>
          {t("из {total}", { total: cores(limits.total_cores) })}</span
        ><button
          type="button"
          class="inline-flex items-center gap-1 rounded-md border px-2 py-1 text-xs hover:bg-muted"
          onclick={() => (limitsOpen = true)}
          ><Gauge class="size-3.5" />{t("Лимиты")}</button
        >
      </div>{/if}
  </Card.Header>
  {#if open}<Card.Content
      class="grid grid-cols-[minmax(0,1.35fr)_minmax(0,1fr)] gap-5"
    >
      <div class="min-w-0">
        <div
          class="relative h-40 w-full"
          role="img"
          aria-label={t("Загрузка процессора по группам за последние 2 минуты")}
          onpointermove={move}
          onpointerleave={() => (hover = null)}
        >
          <svg
            viewBox={`0 0 ${W} ${H}`}
            preserveAspectRatio="none"
            class="absolute inset-0 h-full w-full overflow-visible"
          >
            {#each areas as a}<path
                d={a.d}
                fill={a.color}
                fill-opacity={a.layer < series.length ? 0.55 : 0.35}
                stroke={a.color}
                stroke-width="1"
                vector-effect="non-scaling-stroke"
              />{/each}
            {#if hovered}<line
                x1={x(hovered.t)}
                x2={x(hovered.t)}
                y1="0"
                y2={H}
                stroke="var(--foreground)"
                stroke-opacity=".5"
                vector-effect="non-scaling-stroke"
              />{/if}
          </svg>
          {#each marks as m}<div
              class={`pointer-events-none absolute inset-x-0 border-t border-dashed ${m.cls}`}
              style={`top:${(1 - m.value / (total || 1)) * 100}%`}
            >
              <span
                class="absolute right-0 -top-4 rounded bg-card/80 px-1 text-[10px] leading-4"
                >{m.label}</span
              >
            </div>{/each}
          {#if hovered}<div
              class="pointer-events-none absolute top-1 left-1 rounded-md border bg-popover/95 px-2 py-1 text-[11px] leading-4 shadow-sm tabular-nums"
            >
              <div class="text-muted-foreground">{time(hovered.t)}</div>
              {#each series as s, i}{#if hovered.layers[i] >= 0.05}<div
                    class="flex items-center gap-1.5"
                  >
                    <span
                      class="size-2 rounded-full"
                      style={`background:${s.color}`}
                    ></span><span class="max-w-52 truncate">{s.label}</span><b
                      class="ml-auto pl-2">{cores(hovered.layers[i])}</b
                    >
                  </div>{/if}{/each}
              <div class="flex items-center gap-1.5 text-muted-foreground">
                <span
                  class="size-2 rounded-full"
                  style={`background:${OTHER_COLOR}`}
                ></span>{t("Остальное")}<b class="ml-auto pl-2"
                  >{cores(hovered.layers[series.length])}</b
                >
              </div>
            </div>{/if}
        </div>
        <div
          class="mt-1 text-[10px] leading-3 text-muted-foreground tabular-nums"
        >
          {caption}
        </div>
      </div>

      <ol
        class="min-w-0 space-y-1.5"
        aria-label={t("Самые нагружающие группы")}
      >
        {#each groups.slice(0, LIST_ROWS) as g (g.key)}<li
            class="grid grid-cols-[auto_minmax(0,1fr)_auto] items-center gap-x-2 text-xs"
            title={`${g.label}\n${t("Самый тяжёлый процесс: {detail}", { detail: g.detail })}\n${t("Процессов: {count}", { count: g.processes })}`}
          >
            <span
              class="size-2.5 rounded-full"
              style={`background:${colorOf.get(g.key) ?? OTHER_COLOR}`}
            ></span>
            <div class="min-w-0">
              <div class="flex items-center gap-1.5">
                <span class="truncate font-medium">{g.label}</span>
                <span class="shrink-0 text-[10px] text-muted-foreground"
                  >{KIND[g.kind]}</span
                >{#if limitStatus[g.key]?.throttled}<span
                    class="shrink-0 rounded bg-amber-400/15 px-1 text-[10px] text-amber-400"
                    title={t(
                      "Лимит {cores}: группа работает {percent}% времени",
                      {
                        cores: cores(limitStatus[g.key].cpu_limit_cores ?? 0),
                        percent: Math.round(limitStatus[g.key].duty * 100),
                      },
                    )}>{t("тормозится")}</span
                  >{/if}{#if limitStatus[g.key]?.unreachable}<span
                    class="shrink-0 rounded bg-red-400/15 px-1 text-[10px] text-red-400"
                    title={t(
                      "Выше лимита, но эту нагрузку нельзя притормозить: процессы в терминале, системные программы или чужие паузы",
                    )}>{t("лимит недостижим")}</span
                  >{/if}{#if limitStatus[g.key]?.self_pausing}<span
                    class="shrink-0 rounded bg-muted px-1 text-[10px] text-muted-foreground"
                    title={t(
                      "Группа сама ставит свои процессы на паузу; чтобы не мешать ей, лимит процессора не применяется 10 минут",
                    )}>{t("сама на паузе")}</span
                  >{/if}{#if limitStatus[g.key]?.mem_over}<span
                    class="shrink-0 rounded bg-red-400/15 px-1 text-[10px] text-red-400"
                    title={t("Превышен лимит памяти")}>{t("память")}</span
                  >{/if}{#if limitStatus[g.key]?.gpu_over}<span
                    class="shrink-0 rounded bg-red-400/15 px-1 text-[10px] text-red-400"
                    title={t("Видеокарта {value}%, лимит {limit}%", {
                      value: limitStatus[g.key].gpu_pct?.toFixed(0) ?? "",
                      limit: limitStatus[g.key].gpu_limit_pct ?? "",
                    })}>{t("видеокарта")}</span
                  >{/if}{#if limitStatus[g.key]?.excepted}<span
                    class="shrink-0 text-[10px] text-muted-foreground"
                    title={t("В исключениях: не ограничивается")}
                    >{t("· исключение")}</span
                  >{/if}
              </div>
              <div class="mt-0.5 h-1 w-full rounded-full bg-muted">
                <div
                  class="h-1 rounded-full"
                  style={`width:${Math.min(100, (g.cpu_cores / (total || 1)) * 100)}%;background:${colorOf.get(g.key) ?? OTHER_COLOR}`}
                ></div>
              </div>
            </div>
            <div class="text-right tabular-nums leading-4">
              <b>{cores(g.cpu_cores)}</b>
              <div class="text-[10px] text-muted-foreground">
                {formatBytes(g.memory)} · {t("{count} проц.", {
                  count: g.processes,
                })}
              </div>
            </div>
          </li>{/each}
      </ol>
    </Card.Content>{/if}
</Card.Root>
<LimitsDialog bind:open={limitsOpen} {groups} {limits} {memoryTotal} />
