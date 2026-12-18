<script lang="ts">
  import type { Process } from "$lib/types";
  import { Button } from "$lib/components/ui/button/index.js";
  import * as Table from "$lib/components/ui/table/index.js";
  import { Pin, Info, X } from "@lucide/svelte";
  import { t } from "$lib/i18n";
  export let process: Process;
  export let isPinned: boolean;
  export let onTogglePin: (command: string) => void;
  export let onShowDetails: (process: Process) => void;
  export let onKillProcess: (process: Process) => void;
</script>

<Table.Cell class="actions-cell w-28 pr-3"
  ><div class="flex items-center justify-end gap-1">
    <Button
      variant="ghost"
      size="icon-xs"
      class={isPinned ? "text-primary" : "text-muted-foreground"}
      aria-label={isPinned
        ? t("Открепить {name}", { name: process.name })
        : t("Закрепить {name}", { name: process.name })}
      title={isPinned ? t("Открепить") : t("Закрепить")}
      onclick={() => onTogglePin(process.command)}
      ><Pin class={isPinned ? "fill-primary/20" : ""} /></Button
    ><Button
      variant="ghost"
      size="icon-xs"
      class="text-muted-foreground"
      aria-label={t("Подробности: {name}", { name: process.name })}
      title={t("Показать подробности")}
      onclick={() => onShowDetails(process)}><Info /></Button
    ><Button
      variant="ghost"
      size="icon-xs"
      class="text-muted-foreground hover:bg-destructive/10 hover:text-destructive"
      aria-label={t("Завершить {name}", { name: process.name })}
      title={t("Завершить процесс")}
      onclick={() => onKillProcess(process)}><X /></Button
    >
  </div></Table.Cell
>
