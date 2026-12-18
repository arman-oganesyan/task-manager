<script lang="ts">
  import { trackUsage } from "$lib/utils/telemetry";
  import type { Snippet } from "svelte";
  import * as Sheet from "$lib/components/ui/sheet/index.js";
  import { Button } from "$lib/components/ui/button/index.js";
  import { Badge } from "$lib/components/ui/badge/index.js";
  import { ArrowUpRight, Pause, Play } from "@lucide/svelte";
  import { processStore } from "$lib/stores/processes";
  import { resourceDetailsRequest } from "$lib/stores/layout";
  import type { SystemStats, ResourceSample } from "$lib/types";
  import ResourceDetailsContent from "./ResourceDetailsContent.svelte";
  import ResourceConsumers from "./ResourceConsumers.svelte";
  const panels = {
    cpu: {
      title: "CPU",
      label: "Подробности о CPU",
      description: "Общая загрузка и активность каждого ядра.",
    },
    memory: {
      title: "Память",
      label: "Подробности о памяти",
      description: "Физическая ОЗУ, выделение и подкачка.",
    },
    storage: {
      title: "Диск",
      label: "Подробности о диске",
      description: "Подключённые тома и их свободная ёмкость.",
    },
    system: {
      title: "Система",
      label: "Подробности о системе",
      description: "Операционная система, время работы и нагрузка.",
    },
    network: {
      title: "Сеть",
      label: "Подробности о сети",
      description: "Трафик по сетевым интерфейсам этого компьютера.",
    },
    gpu: {
      title: "Графика",
      label: "Подробности о GPU",
      description: "Показания драйвера этого компьютера.",
    },
  };
  let {
    kind,
    stats,
    history = [],
    isFrozen = false,
    unavailable = false,
    capturedAt = 0,
    open = $bindable(false),
    children,
  }: {
    kind: keyof typeof panels;
    stats?: SystemStats;
    history?: ResourceSample[];
    isFrozen?: boolean;
    unavailable?: boolean;
    capturedAt?: number;
    open?: boolean;
    children?: Snippet;
  } = $props();
  const panel = $derived(panels[kind]);
  $effect(() => {
    if ($resourceDetailsRequest === kind) {
      open = true;
      trackUsage("resource_view", kind);
      resourceDetailsRequest.set(null);
    }
  });
  const headingId = $derived(`resource-details-${kind}`);
  const triggerId = $derived(`resource-trigger-${kind}`);
</script>

<Sheet.Root
  bind:open
  onOpenChange={(open) => {
    if (open) trackUsage("resource_view", kind);
  }}
>
  <Sheet.Trigger id={triggerId}
    >{#snippet child({ props })}<Button
        {...props}
        variant="ghost"
        size="icon-xs"
        aria-label={panel.label}
        title={panel.label}><ArrowUpRight class="size-3.5" /></Button
      >{/snippet}</Sheet.Trigger
  >
  <Sheet.Content
    class="data-[side=right]:sm:max-w-lg"
    onCloseAutoFocus={(event) => {
      event.preventDefault();
      document.getElementById(triggerId)?.focus();
    }}
    onOpenAutoFocus={(event) => {
      event.preventDefault();
      document.getElementById(headingId)?.focus();
    }}
  >
    <Sheet.Header class="border-b border-border pb-4 pr-12">
      <Sheet.Title id={headingId} tabindex={-1} class="outline-none"
        >{panel.title}</Sheet.Title
      >
      <Sheet.Description>{panel.description}</Sheet.Description>
      <div class="mt-1 flex items-center gap-2 text-xs text-muted-foreground">
        {#if unavailable}<Badge variant="destructive"
            >Обновление недоступно</Badge
          >{:else if isFrozen}<Badge variant="secondary">Пауза</Badge
          >{:else}<span
            class="size-1.5 rounded-full bg-[var(--status-running)]"
            aria-hidden="true"
          ></span>{/if}
        <span
          >{capturedAt
            ? `Показания на ${new Date(capturedAt).toLocaleTimeString()}`
            : "Ожидание показаний"}</span
        >
      </div>
    </Sheet.Header>
    <div class="min-h-0 flex-1 overflow-y-auto px-4 pb-5 space-y-5">
      {#if kind === "cpu" || kind === "memory" || kind === "gpu" || kind === "network"}<ResourceConsumers
          {kind}
          {open}
          {isFrozen}
          memoryTotal={stats?.memory_total ?? 0}
        />{/if}
      {#if children}{@render children()}{:else if stats && kind !== "gpu"}<ResourceDetailsContent
          {kind}
          {stats}
          {history}
          {isFrozen}
          {unavailable}
        />{/if}
    </div>
    <Sheet.Footer
      class="shrink-0 flex-row items-center justify-between border-t border-border px-4 py-3"
    >
      <Button
        variant="outline"
        size="sm"
        aria-label={isFrozen
          ? "Возобновить мониторинг"
          : "Приостановить мониторинг"}
        onclick={() => processStore.setIsFrozen(!isFrozen)}
        >{#if isFrozen}<Play />Продолжить{:else}<Pause />Пауза{/if}</Button
      >
      <Sheet.Close
        >{#snippet child({ props })}<Button
            {...props}
            variant="secondary"
            size="sm">Готово</Button
          >{/snippet}</Sheet.Close
      >
    </Sheet.Footer>
  </Sheet.Content>
</Sheet.Root>
