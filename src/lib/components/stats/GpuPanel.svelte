<script lang="ts">
  import * as Card from "$lib/components/ui/card/index.js";
  import { t } from "$lib/i18n";
  import ResourceDetails from "./ResourceDetails.svelte";
  import type { SystemStats } from "$lib/types";
  export let stats: SystemStats;
  export let capturedAt = 0;
  import * as NativeSelect from "$lib/components/ui/native-select/index.js";
  import { Badge } from "$lib/components/ui/badge/index.js";
  import { Gpu } from "@lucide/svelte";
  import { formatBytes } from "$lib/utils";
  import type { GpuDevice, ResourceSample } from "$lib/types";
  import ResourceTrend from "./ResourceTrend.svelte";
  export let gpus: GpuDevice[] = [];
  export let history: ResourceSample[] = [];
  export let isFrozen = false;
  export let unavailable = false;
  let selectedId = "";
  function reconcile(devices: GpuDevice[]) {
    if (!devices.some((g) => g.id === selectedId))
      selectedId =
        devices.find((g) => g.utilization !== null)?.id ?? devices[0]?.id ?? "";
  }
  $: reconcile(gpus);
  $: device =
    gpus.find((g) => g.id === selectedId) ??
    gpus.find((g) => g.utilization !== null) ??
    gpus[0];
  const percent = (v: number | null | undefined) =>
    v == null ? "—" : `${v.toFixed(1)}%`;
  const bytes = (v: number | null | undefined) =>
    v == null ? t("Недоступно") : formatBytes(v);
  // The whole card opens its details; its own controls keep their clicks.
  let detailsOpen = false;
  function openFromCard(event: MouseEvent) {
    const target = event.target as Element | null;
    if (target?.closest("button, a, input, select, label, [role=button]"))
      return;
    detailsOpen = true;
  }
</script>

<Card.Root
  size="sm"
  class="h-60 cursor-pointer gap-3 transition-colors hover:ring-primary/40"
  onclick={openFromCard}
>
  <Card.Header class="grid-cols-[1fr_auto] items-center gap-2">
    <Card.Title
      class="flex items-center gap-2 text-sm font-medium text-muted-foreground"
      ><Badge
        variant="secondary"
        class="size-5 rounded-md border-0 p-0 bg-primary/10 text-primary [&>svg]:size-3!"
        style="--primary:var(--chart-2)"
        aria-hidden="true"><Gpu /></Badge
      >{t("Видеокарта")}</Card.Title
    >
    <ResourceDetails
      bind:open={detailsOpen}
      kind="gpu"
      {stats}
      {capturedAt}
      {isFrozen}
      {unavailable}
      >{#snippet children()}
        {#if gpus.length > 1}<div class="space-y-2">
            <label for="gpu-device" class="text-sm font-medium"
              >{t("Графический адаптер")}</label
            ><NativeSelect.Root
              id="gpu-device"
              value={device?.id ?? ""}
              onchange={(event) => (selectedId = event.currentTarget.value)}
              class="w-full"
              >{#each gpus as gpu}<option value={gpu.id}>{gpu.name}</option
                >{/each}</NativeSelect.Root
            >
          </div>{/if}
        {#if device}
          <div>
            <h3 class="text-lg font-semibold">{device.name}</h3>
            <p class="text-sm text-muted-foreground">
              {device.vendor}{device.cores
                ? t(" · графических ядер: {count}", { count: device.cores })
                : ""}
            </p>
          </div>
          <Card.Root size="sm"
            ><Card.Content class="divide-y divide-border">
              {#each [[t("Загрузка GPU"), device.utilization === null ? t("Недоступно") : percent(device.utilization)], [device.memory_kind === "shared" ? t("Общая память занята") : t("Память GPU занята"), bytes(device.memory_used)], [t("Объём памяти GPU"), device.memory_kind === "shared" ? t("Использует системную память") : bytes(device.memory_total)], [t("Температура"), device.temperature === null ? t("Недоступно") : `${device.temperature.toFixed(0)} °C`], [t("Мощность"), device.power_watts == null ? t("Недоступно") : t( "{value} Вт", { value: device.power_watts.toFixed(1) }, )], [t("Частота ядра"), device.core_clock_mhz == null ? t("Недоступно") : t( "{value} МГц", { value: device.core_clock_mhz }, )]] as [label, value]}<div
                  class="flex justify-between gap-4 py-3 first:pt-0 last:pb-0"
                >
                  <span class="text-muted-foreground">{label}</span><span
                    class="text-right font-medium tabular-nums">{value}</span
                  >
                </div>{/each}
            </Card.Content></Card.Root
          >
          <ResourceTrend
            {history}
            metric="gpu"
            expanded
            label={t("{name}: загрузка", { name: device.name })}
            gpuId={device.id}
            {isFrozen}
            {unavailable}
            unsupported={device.utilization === null}
          />
          <div
            class="rounded-lg border border-border bg-muted/40 p-4 text-sm leading-relaxed space-y-2"
          >
            <p class="font-medium">{t("О показаниях")}</p>
            <p class="text-muted-foreground">
              {device.source}. {device.memory_kind === "shared"
                ? `${t("Общая память GPU является частью системной памяти, а не отдельной видеопамятью.")} `
                : ""}{t(
                "Недоступные счётчики не показываются как ноль. Поддержка зависит от GPU и его драйвера.",
              )}
            </p>
            <p class="text-xs text-muted-foreground">
              {isFrozen
                ? t("Обновление приостановлено в обоих окнах.")
                : t(
                    "История охватывает последние две минуты и хранится в памяти.",
                  )}
            </p>
          </div>
        {:else}<div class="space-y-3 py-6">
            <Gpu class="size-8 text-muted-foreground" />
            <h3 class="font-semibold">{t("Показания GPU недоступны")}</h3>
            <p class="text-sm leading-relaxed text-muted-foreground">
              {t(
                "Task Manager читает данные графических драйверов macOS, NVIDIA NVML и счётчики драйвера AMD в Linux. Для других адаптеров может быть доступен только список устройств. Повышенные права и дополнительный агент мониторинга не требуются.",
              )}
            </p>
          </div>{/if}
      {/snippet}</ResourceDetails
    >
  </Card.Header>
  <Card.Content class="min-h-0 flex-1 gap-2">
    <div>
      <div class="text-2xl leading-8 font-semibold tracking-tight tabular-nums">
        {percent(device?.utilization)}
      </div>
      <p
        class="truncate text-xs leading-4 text-muted-foreground"
        title={device?.name}
      >
        {device?.name ?? t("Поддерживаемый GPU не найден")}
      </p>
    </div>
    <p
      class="text-xs leading-4 text-muted-foreground"
      title={t(
        "Занятая память GPU. Общая память является частью системной памяти.",
      )}
    >
      {#if device?.memory_used != null}{device.memory_kind === "shared"
          ? t("Общая")
          : t("Память")} ·
        <span class="font-medium text-foreground"
          >{formatBytes(device.memory_used)}</span
        >{:else}{t("Набор счётчиков зависит от драйвера")}{/if}
    </p>
    <ResourceTrend
      {history}
      metric="gpu"
      label={t("{name}: загрузка", { name: device?.name ?? "GPU" })}
      gpuId={device?.id}
      {isFrozen}
      {unavailable}
      unsupported={device?.utilization == null}
    />
  </Card.Content>
</Card.Root>
