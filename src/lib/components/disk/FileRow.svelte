<script lang="ts">
  import { Checkbox } from "$lib/components/ui/checkbox/index.js";
  import { Button } from "$lib/components/ui/button/index.js";
  import {
    Disc,
    File,
    FileArchive,
    FileCode,
    FileImage,
    FileMusic,
    FilePlay,
    Folder,
    FolderSearch,
  } from "@lucide/svelte";
  import { formatBytes } from "$lib/utils";
  import { revealInFinder } from "$lib/stores/disk-cleanup";
  import type { Snippet } from "svelte";
  import { t } from "$lib/i18n";

  let {
    path,
    name,
    detail = "",
    size,
    meta = "",
    folder = false,
    checked,
    onCheck,
    onOpen,
    share = null,
    extra,
  }: {
    path: string;
    name: string;
    detail?: string;
    size: number;
    meta?: string;
    folder?: boolean;
    checked: boolean;
    onCheck: (on: boolean) => void;
    onOpen?: () => void;
    /** 0..1 of the parent's size, drawn as a bar under the name. */
    share?: number | null;
    extra?: Snippet;
  } = $props();

  const KINDS: [RegExp, typeof File][] = [
    [/\.(mp4|mov|mkv|avi|m4v|webm|wmv|flv|mpg|mpeg)$/i, FilePlay],
    [/\.(mp3|wav|flac|aac|m4a|ogg|aiff?|caf)$/i, FileMusic],
    [/\.(jpe?g|png|gif|heic|tiff?|raw|cr2|nef|psd|webp|bmp)$/i, FileImage],
    [/\.(zip|rar|7z|tar|gz|tgz|bz2|xz|zst|pkg|xip)$/i, FileArchive],
    [/\.(dmg|iso|img|vmdk|qcow2|vdi|raw|sparseimage|sparsebundle)$/i, Disc],
    [
      /\.(gguf|safetensors|bin|pt|pth|ckpt|onnx|mlmodel|npy|parquet|db|sqlite)$/i,
      FileCode,
    ],
  ];
  const Icon = $derived(
    folder ? Folder : (KINDS.find(([re]) => re.test(name))?.[1] ?? File),
  );
</script>

<div
  class="group flex min-h-11 items-center gap-3 rounded-md px-2 py-1.5 hover:bg-muted/50 {checked
    ? 'bg-primary/5'
    : ''}"
>
  <Checkbox
    {checked}
    onCheckedChange={(on) => onCheck(on === true)}
    aria-label={t("Выбрать {name}", { name })}
  />
  <Icon class="size-4 shrink-0 text-muted-foreground" />
  <div class="min-w-0 flex-1">
    {#if onOpen}<button
        type="button"
        class="block max-w-full truncate text-left text-sm font-medium hover:underline"
        title={path}
        onclick={onOpen}>{name}</button
      >{:else}<p class="truncate text-sm font-medium" title={path}>
        {name}
      </p>{/if}
    {#if detail}<p class="truncate text-xs text-muted-foreground" title={path}>
        {detail}
      </p>{/if}
    {#if share !== null}<div class="mt-1 h-1 rounded-full bg-muted">
        <div
          class="h-1 rounded-full bg-[var(--chart-4)]"
          style="width:{Math.max(1, Math.min(100, share * 100))}%"
        ></div>
      </div>{/if}
  </div>
  {@render extra?.()}
  {#if meta}<span
      class="hidden w-36 shrink-0 text-right text-xs text-muted-foreground md:block"
      >{meta}</span
    >{/if}
  <span class="w-20 shrink-0 text-right text-sm font-medium tabular-nums"
    >{formatBytes(size)}</span
  >
  <Button
    variant="ghost"
    size="icon-xs"
    class="opacity-0 group-hover:opacity-100 focus-visible:opacity-100"
    title={t("Показать в Finder")}
    aria-label={t("Показать {name} в Finder", { name })}
    onclick={() => revealInFinder(path)}><FolderSearch /></Button
  >
</div>
