<script lang="ts">
  import * as AlertDialog from "$lib/components/ui/alert-dialog/index.js";
  import { Button } from "$lib/components/ui/button/index.js";
  import { LoaderCircle } from "@lucide/svelte";
  import { t } from "$lib/i18n";
  export let show = false;
  export let process: { pid: number; name: string } | null = null;
  export let onClose: () => void;
  export let onConfirm: () => Promise<void>;
  export let isKilling = false;
</script>

<AlertDialog.Root
  open={show}
  onOpenChange={(open) => {
    if (!open && !isKilling) onClose();
  }}
  ><AlertDialog.Content
    onEscapeKeydown={(event) => {
      if (isKilling) event.preventDefault();
    }}
    ><AlertDialog.Header
      ><AlertDialog.Title
        >{process?.name
          ? t("Завершить {name}?", { name: process.name })
          : t("Завершить этот процесс?")}</AlertDialog.Title
      ><AlertDialog.Description
        >{t(
          "Выбранный процесс будет остановлен. Несохранённые данные могут быть потеряны.",
        )}</AlertDialog.Description
      ></AlertDialog.Header
    >{#if process}<div
        class="rounded-md border border-border bg-muted/50 px-4 py-3"
      >
        <p class="break-all text-sm font-medium">{process.name}</p>
        <p class="mt-1 font-mono text-xs text-muted-foreground">
          PID {process.pid}
        </p>
      </div>{/if}<AlertDialog.Footer
      ><AlertDialog.Cancel disabled={isKilling}
        >{t("Отмена")}</AlertDialog.Cancel
      ><Button
        variant="destructive"
        disabled={isKilling || !process}
        onclick={onConfirm}
        >{#if isKilling}<LoaderCircle class="animate-spin" />{t(
            "Завершение…",
          )}{:else}{t("Завершить процесс")}{/if}</Button
      ></AlertDialog.Footer
    ></AlertDialog.Content
  ></AlertDialog.Root
>
