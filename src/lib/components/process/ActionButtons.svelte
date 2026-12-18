<script lang="ts">
  import type { Process } from "$lib/types";
  import { Button } from "$lib/components/ui/button/index.js";
  import * as Table from "$lib/components/ui/table/index.js";
  import { Pin, Info, X } from "@lucide/svelte";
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
      aria-label={`${isPinned ? "Открепить" : "Закрепить"} ${process.name}`}
      title={isPinned ? "Открепить" : "Закрепить"}
      onclick={() => onTogglePin(process.command)}
      ><Pin class={isPinned ? "fill-primary/20" : ""} /></Button
    ><Button
      variant="ghost"
      size="icon-xs"
      class="text-muted-foreground"
      aria-label={`Подробности: ${process.name}`}
      title="Показать подробности"
      onclick={() => onShowDetails(process)}><Info /></Button
    ><Button
      variant="ghost"
      size="icon-xs"
      class="text-muted-foreground hover:bg-destructive/10 hover:text-destructive"
      aria-label={`Завершить ${process.name}`}
      title="Завершить процесс"
      onclick={() => onKillProcess(process)}><X /></Button
    >
  </div></Table.Cell
>
