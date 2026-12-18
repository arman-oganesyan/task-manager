<script lang="ts">
  import DiskCleanup from "$lib/components/disk/DiskCleanup.svelte";
  import { t } from "$lib/i18n";
  import { diskCleanupOpen } from "$lib/stores/disk-cleanup";
  import { Button } from "$lib/components/ui/button/index.js";
  import { ArrowUpRight } from "@lucide/svelte";
  import * as Card from "$lib/components/ui/card/index.js";
  import { Badge } from "$lib/components/ui/badge/index.js";
  import { HardDrive } from "@lucide/svelte";
  import { Progress } from "$lib/components/ui/progress/index.js";
  import StatItem from "./StatItem.svelte";
  import { formatBytes } from "$lib/utils";
  import { formatUsagePercentage } from "$lib/utils/metrics.js";
  export let diskTotalBytes: number;
  export let diskUsedBytes: number;
  export let diskFreeBytes: number;
  $: ready = Number.isFinite(diskTotalBytes) && diskTotalBytes > 0;
  $: percentage = ready
    ? Math.max(0, Math.min(100, (diskUsedBytes / diskTotalBytes) * 100))
    : null;
</script>

<!-- The whole card opens the disk explorer; the arrow is its keyboard target. -->
<Card.Root
  size="sm"
  class="h-60 cursor-pointer gap-3 transition-colors hover:ring-[var(--chart-4)]/50"
  onclick={() => diskCleanupOpen.set(true)}
>
  <Card.Header class="grid-cols-[1fr_auto] items-center gap-2">
    <Card.Title
      class="flex items-center gap-2 text-sm font-medium text-muted-foreground"
      ><Badge
        variant="secondary"
        class="size-5 rounded-md border-0 p-0 bg-primary/10 text-primary [&>svg]:size-3!"
        style="--primary:var(--chart-4)"
        aria-hidden="true"><HardDrive /></Badge
      >{t("Диск")}</Card.Title
    ><Button
      variant="ghost"
      size="icon-xs"
      aria-label={t("Что занимает место на диске")}
      title={t("Что занимает место на диске")}
      onclick={(event) => {
        event.stopPropagation();
        diskCleanupOpen.set(true);
      }}><ArrowUpRight class="size-3.5" /></Button
    ></Card.Header
  >
  <Card.Content class="min-h-0 flex-1 gap-2">
    <div>
      <div class="text-2xl leading-8 font-semibold tracking-tight tabular-nums">
        {ready ? formatBytes(diskFreeBytes) : "—"}
      </div>
      <p class="text-xs leading-4 text-muted-foreground">
        {ready
          ? t("свободно из {total}", { total: formatBytes(diskTotalBytes) })
          : t("свободно из неизвестного объёма")}
      </p>
    </div>
    <StatItem
      label={t("Занято")}
      value={ready ? formatBytes(diskUsedBytes) : t("Недоступно")}
    />
    <div class="mt-auto space-y-2 pb-0.5">
      <Progress
        value={percentage}
        class="h-2"
        style="--primary:var(--chart-4)"
        aria-label={t("Занятая ёмкость диска")}
        aria-valuetext={percentage === null
          ? t("Недоступно")
          : t("занято {percent}%; свободно {free}", {
              percent: percentage.toFixed(1),
              free: formatBytes(diskFreeBytes),
            })}
      />
      <div
        class="flex justify-between gap-2 text-[10px] text-muted-foreground tabular-nums"
      >
        <span class="flex items-center gap-1.5"
          ><span
            class="size-1.5 rounded-full bg-[var(--chart-4)]"
            aria-hidden="true"
          ></span>{percentage === null
            ? t("Недоступно")
            : t("занято {value}", {
                value:
                  formatUsagePercentage(diskUsedBytes, diskTotalBytes) ??
                  t("Н/Д"),
              })}</span
        ><span
          >{percentage === null
            ? ""
            : t("свободно {percent}%", {
                percent: (100 - percentage).toFixed(1),
              })}</span
        >
      </div>
    </div></Card.Content
  ></Card.Root
>
<DiskCleanup
  bind:open={$diskCleanupOpen}
  diskTotal={diskTotalBytes}
  diskUsed={diskUsedBytes}
  diskFree={diskFreeBytes}
/>
