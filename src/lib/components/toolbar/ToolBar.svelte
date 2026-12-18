<script lang="ts">
  import CollapseToggle from "$lib/components/CollapseToggle.svelte";
  import { statusLabel } from "$lib/utils";
  import { locale, t } from "$lib/i18n";
  import SearchBox from "./SearchBox.svelte";
  import FilterToggle from "./FilterToggle.svelte";
  import ColumnToggle from "./ColumnToggle.svelte";
  import { Button } from "$lib/components/ui/button/index.js";
  import { Badge } from "$lib/components/ui/badge/index.js";
  import * as ToggleGroup from "$lib/components/ui/toggle-group/index.js";
  import { List, GitBranch, X } from "@lucide/svelte";
  export let searchTerm: string;
  export let columns: {
    id: string;
    label: string;
    visible: boolean;
    required?: boolean;
  }[];
  export let totalProcesses = 0;
  export let matchingProcesses = 0;
  export let viewMode: "flat" | "tree" = "flat";
  export let expandedCount = 0;
  export let onViewChange: (view: "flat" | "tree") => void;
  export let onCollapseAll: () => void;
  export let onClearFilters: () => void;
  export let open = true;
  export let onToggle: () => void = () => {};
  export let filters: {
    cpu: { operator: string; value: number; enabled: boolean };
    gpu: { operator: string; value: number; enabled: boolean };
    ram: { operator: string; value: number; enabled: boolean };
    runtime: { operator: string; value: number; enabled: boolean };
    status: { values: string[]; enabled: boolean };
  };
  $: searchActive =
    !!searchTerm.trim() ||
    Object.values(filters).some((filter) => filter.enabled);
  $: activeFilters = [
    ...(searchTerm.trim()
      ? [t("Поиск: {query}", { query: searchTerm.trim() })]
      : []),
    ...(filters.cpu.enabled
      ? [`CPU ${filters.cpu.operator} ${filters.cpu.value}%`]
      : []),
    ...(filters.gpu.enabled
      ? [`GPU ${filters.gpu.operator} ${filters.gpu.value}%`]
      : []),
    ...(filters.ram.enabled
      ? [
          t("Память {operator} {value} МБ", {
            operator: filters.ram.operator,
            value: filters.ram.value,
          }),
        ]
      : []),
    ...(filters.runtime.enabled
      ? [
          t("Время работы {operator} {value} мин", {
            operator: filters.runtime.operator,
            value: filters.runtime.value,
          }),
        ]
      : []),
    ...(filters.status.enabled
      ? [
          t("Статус: {values}", {
            values: filters.status.values.map(statusLabel).join(", "),
          }),
        ]
      : []),
  ];
</script>

<div class="toolbar shrink-0 border-y border-border bg-card px-4 py-3">
  <div class="flex items-center gap-3">
    <CollapseToggle {open} label={t("процессы")} {onToggle} />
    <h2 class="mr-1 shrink-0 text-sm font-semibold">
      {t("Процессы")}
      <span class="ml-1 font-normal text-muted-foreground"
        >{totalProcesses.toLocaleString(locale())}</span
      >
    </h2>
    <SearchBox bind:searchTerm /><FilterToggle bind:filters />
    <div class="ml-auto flex shrink-0 items-center gap-2">
      <ToggleGroup.Root
        type="single"
        value={viewMode}
        onValueChange={(value) => {
          if (value === "flat" || value === "tree") onViewChange(value);
        }}
        variant="outline"
        size="sm"
        aria-label={t("Вид процессов")}
      >
        <ToggleGroup.Item value="flat" aria-label={t("Список")}
          ><List class="size-3.5" />{t("Список")}</ToggleGroup.Item
        >
        <ToggleGroup.Item value="tree" aria-label={t("Дерево")}
          ><GitBranch class="size-3.5" />{t("Дерево")}</ToggleGroup.Item
        >
      </ToggleGroup.Root><ColumnToggle {columns} />
    </div>
  </div>
  {#if searchActive || viewMode === "tree"}
    <div
      class="mt-2 flex flex-wrap items-center gap-2 text-xs text-muted-foreground"
    >
      {#if searchActive}<span
          >{t("Совпадений: {count} из {total} процессов", {
            count: matchingProcesses.toLocaleString(locale()),
            total: totalProcesses.toLocaleString(locale()),
          })}</span
        >{#each activeFilters as label}<Badge
            variant="secondary"
            class="max-w-64 font-normal"
            ><span class="truncate" title={label}>{label}</span></Badge
          >{/each}<Button
          variant="ghost"
          size="sm"
          class="h-6 px-2 text-xs"
          onclick={onClearFilters}
          ><X class="size-3" />{t("Сбросить всё")}</Button
        >{/if}
      {#if viewMode === "tree"}<span
          title={t(
            "CPU семейства суммирует загрузку процессов. ОЗУ семейства суммирует физическую память; общие страницы могут учитываться повторно.",
          )}
          >{searchActive
            ? t(
                "Подходящие ветки развёрнуты · итоги включают скрытые дочерние процессы",
              )
            : t("Семейства приложений · суммарные CPU и память")}</span
        ><Button
          variant="ghost"
          size="sm"
          class="ml-auto h-6 text-xs"
          disabled={searchActive || expandedCount === 0}
          onclick={onCollapseAll}>{t("Свернуть всё")}</Button
        >{/if}
    </div>
  {/if}
</div>
