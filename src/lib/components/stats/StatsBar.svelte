<script lang="ts">
  import GpuPanel from "./GpuPanel.svelte";
  import { t } from "$lib/i18n";
  import GroupsPanel from "./GroupsPanel.svelte";
  import * as Tooltip from "$lib/components/ui/tooltip/index.js";
  import CollapseToggle from "$lib/components/CollapseToggle.svelte";
  import { layoutStore } from "$lib/stores/layout";
  import { formatBytes } from "$lib/utils";
  import type {
    SystemStats,
    ResourceSample,
    GpuDevice,
    ProcessGroup,
    CpuLimits,
    GroupLimitStatus,
  } from "$lib/types";
  import {
    CpuPanel,
    MemoryPanel,
    StoragePanel,
    SystemPanel,
    NetworkPanel,
  } from "$lib/components";
  export let systemStats: SystemStats | null = null;
  export let history: ResourceSample[] = [];
  export let gpus: GpuDevice[] = [];
  export let capturedAt = 0;
  export let isFrozen = false;
  export let unavailable = false;
  export let groups: ProcessGroup[] = [];
  export let cpuLimits: CpuLimits | null = null;
  export let limitStatus: Record<string, GroupLimitStatus> = {};

  $: cpuAverage = systemStats?.cpu_usage.length
    ? systemStats.cpu_usage.reduce((a, b) => a + b, 0) /
      systemStats.cpu_usage.length
    : null;
  $: gpuUtil = gpus.find((g) => g.utilization != null)?.utilization ?? null;
  $: summary = systemStats
    ? [
        cpuAverage === null
          ? null
          : t("Процессор {value}%", { value: cpuAverage.toFixed(0) }),
        t("Память {used} из {total}", {
          used: formatBytes(systemStats.memory_used),
          total: formatBytes(systemStats.memory_total),
        }),
        gpuUtil === null
          ? null
          : t("Видеокарта {value}%", { value: gpuUtil.toFixed(0) }),
        t("Диск свободно {free}", {
          free: formatBytes(systemStats.disk_free_bytes),
        }),
      ]
        .filter(Boolean)
        .join(" · ")
    : "";
</script>

{#if systemStats}<Tooltip.Provider delayDuration={150}
    ><div class="block-header">
      <CollapseToggle
        open={$layoutStore.resources}
        label={t("ресурсы")}
        onToggle={() => layoutStore.toggle("resources")}
      /><span class="text-sm font-semibold">{t("Ресурсы")}</span
      >{#if !$layoutStore.resources}<span
          class="truncate text-xs text-muted-foreground tabular-nums"
          >{summary}</span
        >{/if}
    </div>
    {#if $layoutStore.resources}<section
        class="resource-grid shrink-0"
        aria-label={t("Ресурсы системы")}
      >
        <CpuPanel
          stats={systemStats}
          {capturedAt}
          cpuUsage={systemStats.cpu_usage}
          limits={cpuLimits}
          {history}
          {isFrozen}
          {unavailable}
        /><MemoryPanel
          stats={systemStats}
          {capturedAt}
          {history}
          {isFrozen}
          {unavailable}
          memoryTotal={systemStats.memory_total}
          memoryUsed={systemStats.memory_used}
          memoryFree={systemStats.memory_free}
        /><GpuPanel
          stats={systemStats}
          {capturedAt}
          {gpus}
          {history}
          {isFrozen}
          {unavailable}
        /><StoragePanel
          diskTotalBytes={systemStats.disk_total_bytes}
          diskUsedBytes={systemStats.disk_used_bytes}
          diskFreeBytes={systemStats.disk_free_bytes}
        /><SystemPanel
          stats={systemStats}
          {capturedAt}
          {isFrozen}
          {unavailable}
          uptime={systemStats.uptime}
          loadAvg={systemStats.load_avg}
        /><NetworkPanel
          stats={systemStats}
          {capturedAt}
          {history}
          {isFrozen}
          {unavailable}
          networkRxBytes={systemStats.network_rx_bytes}
          networkTxBytes={systemStats.network_tx_bytes}
        />
      </section>{/if}{#if cpuLimits}<section
        class="groups-row shrink-0"
        aria-label={t("Кто занимает процессор")}
      >
        <GroupsPanel
          {groups}
          {history}
          limits={cpuLimits}
          {limitStatus}
          memoryTotal={systemStats.memory_total}
          open={$layoutStore.groups}
          onToggle={() => layoutStore.toggle("groups")}
          {isFrozen}
          {unavailable}
        />
      </section>{/if}</Tooltip.Provider
  >{/if}
