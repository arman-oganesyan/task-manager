<script lang="ts">
  import { invoke } from "@tauri-apps/api/core";
  import { t, locale } from "$lib/i18n";
  import { onDestroy } from "svelte";
  import * as Card from "$lib/components/ui/card/index.js";
  import { ChevronDown, Thermometer } from "@lucide/svelte";

  type Sensor = { key: string; celsius: number };
  type Group = {
    kind: string;
    label: string;
    max: number;
    average: number;
    sensors: Sensor[];
  };
  type Reply = { groups: Group[]; note: string | null };

  let {
    kinds = null,
    isFrozen = false,
  }: {
    /** Only these parts ("cpu", "memory"…); all when null. */
    kinds?: string[] | null;
    isFrozen?: boolean;
  } = $props();

  let reply = $state<Reply | null>(null);
  let error = $state("");
  let readAt = $state(0);
  let expanded = $state<Record<string, boolean>>({});
  let timer: ReturnType<typeof setTimeout> | undefined;
  let generation = 0;

  async function load(current: number) {
    try {
      const next = await invoke<Reply>("temperatures");
      if (current !== generation) return;
      reply = next;
      readAt = Date.now();
      error = "";
    } catch (e) {
      if (current === generation) error = String(e);
    } finally {
      if (current === generation) timer = setTimeout(() => load(current), 3000);
    }
  }

  $effect(() => {
    const current = ++generation;
    clearTimeout(timer);
    if (!isFrozen) load(current);
    return () => {
      generation++;
      clearTimeout(timer);
    };
  });
  onDestroy(() => clearTimeout(timer));

  const groups = $derived(
    (reply?.groups ?? []).filter((g) => !kinds || kinds.includes(g.kind)),
  );

  // Apple Silicon throttles around 100-105 °C; the colours only hint.
  function tone(celsius: number) {
    if (celsius >= 95) return "text-destructive";
    if (celsius >= 80) return "text-amber-500";
    return "";
  }
  const deg = (c: number) => `${c.toFixed(0)} °C`;
</script>

<Card.Root size="sm">
  <Card.Header>
    <Card.Title class="flex items-center gap-2 text-sm"
      ><Thermometer class="size-4" />{t("Температура")}</Card.Title
    >
    <Card.Description>
      {t(
        "Датчики контроллера SMC. Показано самое горячее место и среднее по датчикам узла.",
      )}
    </Card.Description>
  </Card.Header>
  <Card.Content class="space-y-1">
    {#if error}<p class="text-sm text-destructive">{error}</p>
    {:else if !reply}<p class="text-sm text-muted-foreground">
        {isFrozen ? t("Мониторинг на паузе.") : t("Читаю датчики…")}
      </p>
    {:else if !groups.length}<p class="text-sm text-muted-foreground">
        {reply.note ?? t("Этот Mac не отдаёт таких датчиков.")}
      </p>
    {:else}
      {#each groups as group (group.kind)}<div>
          <button
            class="flex w-full items-baseline gap-2 rounded-md px-1 py-1 text-left hover:bg-muted/60"
            onclick={() =>
              (expanded = { ...expanded, [group.kind]: !expanded[group.kind] })}
            aria-expanded={!!expanded[group.kind]}
          >
            <span class="min-w-0 flex-1 truncate text-sm">{group.label}</span>
            <span class="text-[11px] text-muted-foreground tabular-nums"
              >{t("среднее {value}", { value: deg(group.average) })}</span
            >
            <span
              class={`w-14 text-right text-sm font-semibold tabular-nums ${tone(group.max)}`}
              >{deg(group.max)}</span
            >
            <ChevronDown
              class={`size-3.5 shrink-0 self-center text-muted-foreground transition-transform ${expanded[group.kind] ? "rotate-180" : ""}`}
            />
          </button>
          {#if expanded[group.kind]}<div
              class="mb-1 grid grid-cols-[repeat(auto-fill,minmax(5.5rem,1fr))] gap-x-3 gap-y-0.5 px-1 text-[11px]"
            >
              {#each group.sensors as sensor (sensor.key)}<span
                  class="flex justify-between gap-1 tabular-nums"
                  title={t("Ключ SMC {key}", { key: sensor.key })}
                  ><span class="font-mono text-muted-foreground"
                    >{sensor.key}</span
                  ><span class={tone(sensor.celsius)}
                    >{sensor.celsius.toFixed(1)}°</span
                  ></span
                >{/each}
            </div>{/if}
        </div>{/each}
      <p class="pt-1 text-[11px] text-muted-foreground">
        {t(
          "Датчиков: {count}. Обновлено в {time}. Apple не документирует датчики, поэтому узлы определены по названиям ключей.",
          {
            count: groups.reduce((n, g) => n + g.sensors.length, 0),
            time: new Date(readAt).toLocaleTimeString(locale()),
          },
        )}
      </p>
    {/if}
  </Card.Content>
</Card.Root>
