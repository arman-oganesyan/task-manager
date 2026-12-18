<script lang="ts">
  import { ChevronDown } from "@lucide/svelte";
  import { t } from "$lib/i18n";
  let {
    open,
    label,
    onToggle,
  }: { open: boolean; label: string; onToggle: () => void } = $props();
</script>

<button
  type="button"
  class="inline-flex size-6 shrink-0 items-center justify-center rounded-md text-muted-foreground hover:bg-muted hover:text-foreground focus-visible:outline-2 focus-visible:outline-ring"
  aria-expanded={open}
  aria-label={open
    ? t("Свернуть: {label}", { label })
    : t("Развернуть: {label}", { label })}
  title={open ? t("Свернуть") : t("Развернуть")}
  onclick={onToggle}
>
  <ChevronDown
    class={`size-4 transition-transform ${open ? "" : "-rotate-90"}`}
  />
</button>
