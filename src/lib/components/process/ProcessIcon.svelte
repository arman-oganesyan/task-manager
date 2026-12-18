<script lang="ts">
  import { onDestroy } from "svelte";
  import { Bot, Cog, SquareTerminal } from "@lucide/svelte";
  import { getNativeProcessIcon } from "$lib/stores/native-icons";
  import { processKind, PROCESS_KIND_TITLE } from "$lib/utils/process-kind.js";
  import type { Process } from "$lib/types";
  export let pid: number | undefined = undefined;
  export let startTime: number | undefined = undefined;
  export let size: number = 16;
  /** Used only to pick a placeholder when the process has no app icon. */
  export let process: Pick<Process, "name" | "command" | "user"> | null = null;
  let nativeIcon: string | null = null;
  let generation = 0;
  async function load(pid: number | undefined, start: number | undefined) {
    const current = ++generation;
    nativeIcon = null;
    if (
      pid === undefined ||
      start === undefined ||
      typeof window === "undefined"
    )
      return;
    const icon = await getNativeProcessIcon(pid, start);
    // Recycled rows and closed details must not receive an earlier process's icon.
    if (current === generation) nativeIcon = icon;
  }
  $: load(pid, startTime);
  // Agent CLIs ship in a bare .app whose icon is a blank page; the robot says more.
  $: kind = processKind(process);
  $: Placeholder =
    kind === "agent" ? Bot : kind === "system" ? Cog : SquareTerminal;
  onDestroy(() => {
    generation++;
  });
</script>

{#if nativeIcon && kind !== "agent"}<img
    class="shrink-0 object-contain"
    style={`width:${size}px;height:${size}px`}
    src={nativeIcon}
    alt=""
    aria-hidden="true"
    height={size}
    width={size}
    draggable="false"
    on:error={() => {
      if (nativeIcon) nativeIcon = null;
    }}
  />{:else}<span
    class={`inline-flex shrink-0 items-center justify-center ${kind === "agent" ? "text-primary" : "text-muted-foreground"}`}
    style={`width:${size}px;height:${size}px`}
    title={PROCESS_KIND_TITLE[kind]}
    ><Placeholder
      size={Math.round(size * 0.9)}
      strokeWidth={1.75}
      aria-hidden="true"
    /></span
  >{/if}
