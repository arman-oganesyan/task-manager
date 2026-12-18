<script lang="ts">
  import { platform } from "@tauri-apps/plugin-os";
  import { invoke } from "@tauri-apps/api/core";
  import { settingsStore } from "$lib/stores/settings";
  import { Button } from "$lib/components/ui/button/index.js";
  import * as DropdownMenu from "$lib/components/ui/dropdown-menu/index.js";
  import ThemeSwitcher from "./ThemeSwitcher.svelte";
  import { t, formatNumber } from "$lib/i18n";
  import {
    Pause,
    Play,
    PanelsTopLeft,
    Ellipsis,
    Settings2,
    Info,
    RefreshCw,
  } from "@lucide/svelte";
  export let isFrozen: boolean;
  export let onPause: (value: boolean) => void;
  let actionError = "";
  let settingsShortcut = "Ctrl+,";
  try {
    if (platform() === "macos") settingsShortcut = "⌘,";
  } catch {
    /* Browser preview. */
  }
  async function command(name: string, args?: Record<string, unknown>) {
    try {
      await invoke(name, args);
      actionError = "";
    } catch (error) {
      actionError = String(error);
    }
  }
</script>

<div
  class="title-bar flex h-12 shrink-0 items-center gap-3 border-b border-border bg-card pl-24 pr-4"
  data-tauri-drag-region
>
  <div
    class="pointer-events-none flex items-center gap-2"
    data-tauri-drag-region
  >
    <img src="/32x32.png" alt="" class="size-5" />
    <h1 class="text-sm font-semibold tracking-tight">Task Manager</h1>
  </div>
  <div class="h-full min-w-4 flex-1" data-tauri-drag-region></div>
  <div class="flex items-center gap-1">
    <span
      class="mr-2 flex items-center gap-1.5 text-xs text-muted-foreground"
      role="status"
      ><span
        class={`size-1.5 rounded-full ${isFrozen ? "bg-muted-foreground" : "bg-[var(--status-running)]"}`}
      ></span>{isFrozen
        ? t("Пауза")
        : t("Онлайн · {seconds} с", {
            seconds: formatNumber(
              $settingsStore.behavior.refreshRate === 1000
                ? 1.5
                : $settingsStore.behavior.refreshRate / 1000,
            ),
          })}</span
    >
    <Button
      variant={isFrozen ? "secondary" : "ghost"}
      size="icon-sm"
      aria-label={isFrozen
        ? t("Возобновить обновление")
        : t("Приостановить обновление")}
      title={isFrozen
        ? t("Возобновить обновление")
        : t("Приостановить обновление")}
      aria-pressed={isFrozen}
      onclick={() => onPause(!isFrozen)}
      >{#if isFrozen}<Play />{:else}<Pause />{/if}</Button
    >
    <Button
      variant="ghost"
      size="icon-sm"
      aria-label={t("Открыть обзор в строке меню")}
      title={t("Обзор в строке меню")}
      onclick={() => command("show_companion")}><PanelsTopLeft /></Button
    >
    <div class="mx-1 h-4 w-px bg-border"></div>
    <ThemeSwitcher />
    <DropdownMenu.Root
      ><DropdownMenu.Trigger
        >{#snippet child({ props })}<Button
            {...props}
            variant="ghost"
            size="icon-sm"
            aria-label={t("Меню Task Manager")}><Ellipsis /></Button
          >{/snippet}</DropdownMenu.Trigger
      >
      <DropdownMenu.Content align="end" class="w-60">
        <DropdownMenu.Item onclick={() => command("open_settings")}
          ><Settings2 />{t("Настройки…")}<DropdownMenu.Shortcut
            >{settingsShortcut}</DropdownMenu.Shortcut
          ></DropdownMenu.Item
        >
        <DropdownMenu.Separator />
        <DropdownMenu.Item
          onclick={() => command("open_about", { check: false })}
          ><Info />{t("О Task Manager")}</DropdownMenu.Item
        >
        <DropdownMenu.Item
          onclick={() => command("open_about", { check: true })}
          ><RefreshCw />{t("Проверить обновления…")}</DropdownMenu.Item
        >
        <DropdownMenu.Separator /><DropdownMenu.Item
          onclick={() => command("quit_app")}
          >{t("Выйти из Task Manager")}</DropdownMenu.Item
        >
      </DropdownMenu.Content>
    </DropdownMenu.Root>
  </div>
</div>
{#if actionError}<div
    role="alert"
    class="flex shrink-0 items-center justify-between gap-3 border-b border-border bg-card px-4 py-2 text-xs text-destructive"
  >
    <span>{actionError}</span><Button
      variant="ghost"
      size="sm"
      onclick={() => (actionError = "")}>{t("Закрыть")}</Button
    >
  </div>{/if}
