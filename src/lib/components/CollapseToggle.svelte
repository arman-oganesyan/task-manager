<script lang="ts">
  import { ChevronDown } from "@lucide/svelte";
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
  aria-label={open ? `Свернуть: ${label}` : `Развернуть: ${label}`}
  title={open ? "Свернуть" : "Развернуть"}
  onclick={onToggle}
>
  <ChevronDown
    class={`size-4 transition-transform ${open ? "" : "-rotate-90"}`}
  />
</button>
