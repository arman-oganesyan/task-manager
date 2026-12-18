<script lang="ts">
  import { onMount } from "svelte";
  import { t, tn, locale } from "$lib/i18n";
  import { Checkbox } from "$lib/components/ui/checkbox/index.js";
  import { Label } from "$lib/components/ui/label/index.js";
  import * as Card from "$lib/components/ui/card/index.js";
  import * as NativeSelect from "$lib/components/ui/native-select/index.js";
  import { Progress } from "$lib/components/ui/progress/index.js";
  import { Input } from "$lib/components/ui/input/index.js";
  import { Button } from "$lib/components/ui/button/index.js";
  import { ArrowDown, ArrowUp, HardDrive, Network } from "@lucide/svelte";
  import { formatBytes, formatUptime } from "$lib/utils";
  import type { SystemStats, ResourceSample } from "$lib/types";
  import ResourceTrend from "./ResourceTrend.svelte";
  import Temperatures from "./Temperatures.svelte";
  let {
    kind,
    stats,
    history,
    isFrozen,
    unavailable,
  }: {
    kind: "cpu" | "memory" | "storage" | "system" | "network";
    stats: SystemStats;
    history: ResourceSample[];
    isFrozen: boolean;
    unavailable: boolean;
  } = $props();
  let volumeMount = $state("");
  let interfaceSearch = $state("");
  let includeUnused = $state(false);
  let interfaceOrder = $state<string[]>([]);
  // Prioritize observed traffic on open, then keep rows stable while reading.
  onMount(() => {
    interfaceOrder = [...stats.details.interfaces]
      .sort(
        (a, b) =>
          (b.received ?? 0) +
            (b.sent ?? 0) -
            ((a.received ?? 0) + (a.sent ?? 0)) ||
          b.received_total + b.sent_total - (a.received_total + a.sent_total) ||
          a.name.localeCompare(b.name, locale()),
      )
      .map((i) => i.name);
  });
  const details = $derived(stats.details);
  const identity = $derived(details.identity);
  const cpu = $derived(
    stats.cpu_usage.length
      ? stats.cpu_usage.reduce((a, b) => a + b, 0) / stats.cpu_usage.length
      : null,
  );
  const memory = $derived(
    stats.memory_total > 0
      ? Math.min(100, (stats.memory_used / stats.memory_total) * 100)
      : null,
  );
  const volume = $derived(
    details.volumes.find((v) => v.mount === volumeMount) ??
      details.volumes.find((v) => v.mount === "/") ??
      details.volumes[0],
  );
  const volumeUsage = $derived(
    volume && volume.total > 0
      ? Math.max(
          0,
          Math.min(
            100,
            ((volume.total - volume.available) / volume.total) * 100,
          ),
        )
      : null,
  );
  const interfaceRanks = $derived(
    new Map(interfaceOrder.map((name, index) => [name, index])),
  );
  const interfaces = $derived(
    details.interfaces
      .filter(
        (i) =>
          (includeUnused ||
            interfaceSearch.trim() ||
            i.received_total > 0 ||
            i.sent_total > 0 ||
            i.received === null ||
            i.sent === null) &&
          i.name.toLowerCase().includes(interfaceSearch.trim().toLowerCase()),
      )
      .sort(
        (a, b) =>
          (interfaceRanks.get(a.name) ?? Infinity) -
            (interfaceRanks.get(b.name) ?? Infinity) ||
          a.name.localeCompare(b.name, locale()),
      ),
  );
  const LOAD_MINUTES = [1, 5, 15];
  const percent = (value: number | null) =>
    value === null || !Number.isFinite(value)
      ? t("Недоступно")
      : `${value.toFixed(1)}%`;
  const rate = (value: number | null) =>
    value === null
      ? t("Недоступно")
      : t("{value}/с", { value: formatBytes(value) });
</script>

{#snippet facts(items: [string, string][])}
  <Card.Root size="sm"
    ><Card.Content class="gap-0 divide-y divide-border">
      {#each items as [label, value]}<div
          class="flex justify-between gap-4 py-3 first:pt-0 last:pb-0"
        >
          <span class="text-sm text-muted-foreground">{label}</span><span
            class="min-w-0 max-w-[65%] break-words text-right text-sm font-medium tabular-nums"
            data-selectable>{value}</span
          >
        </div>{/each}
    </Card.Content></Card.Root
  >
{/snippet}
{#snippet note(text: string)}<p
    class="rounded-lg border border-border bg-muted/40 p-4 text-sm leading-relaxed text-muted-foreground"
  >
    {text}
  </p>{/snippet}

{#if kind === "cpu"}
  <div>
    <h3 class="text-lg font-semibold">
      {identity.cpu_model ?? t("Процессор")}
    </h3>
    <p class="mt-1 text-sm text-muted-foreground">
      {t("Логических процессоров: {count} · {arch}", {
        count: stats.cpu_usage.length,
        arch: identity.architecture,
      })}
    </p>
  </div>
  {@render facts([
    [t("Средняя загрузка"), percent(cpu)],
    [
      t("Физические ядра"),
      identity.physical_cores === null
        ? t("Недоступно")
        : String(identity.physical_cores),
    ],
    [t("Логические процессоры"), String(stats.cpu_usage.length)],
  ])}
  <section class="space-y-2" aria-label={t("История загрузки CPU")}>
    <h3 class="text-sm font-medium">{t("Загрузка во времени")}</h3>
    <ResourceTrend
      {history}
      metric="cpu"
      label={t("Загрузка CPU")}
      expanded
      {isFrozen}
      {unavailable}
    />
  </section>
  <Card.Root size="sm"
    ><Card.Header
      ><Card.Title class="text-sm">{t("Нагрузка по ядрам")}</Card.Title
      ><Card.Description
        >{t("Нагрузка каждого ядра показана от 0 до 100%.")}</Card.Description
      ></Card.Header
    ><Card.Content class="grid grid-cols-2 gap-x-5 gap-y-4">
      {#each stats.cpu_usage as value, index}<div class="min-w-0 space-y-1.5">
          <div class="flex justify-between gap-2 text-xs">
            <span class="text-muted-foreground"
              >{t("Ядро {index}", { index })}</span
            ><span class="tabular-nums">{percent(value)}</span>
          </div>
          <Progress
            value={Number.isFinite(value)
              ? Math.max(0, Math.min(100, value))
              : null}
            aria-label={t("Загрузка ядра {index}", { index })}
            aria-valuetext={percent(value)}
            style="--primary:var(--chart-1)"
          />
        </div>{:else}<p class="col-span-2 text-sm text-muted-foreground">
          {t("Показания ядер недоступны.")}
        </p>{/each}
    </Card.Content></Card.Root
  >
  <Temperatures kinds={["cpu", "memory"]} {isFrozen} />
  {@render note(
    t(
      "В обзоре показана средняя загрузка по логическим процессорам. Отдельный процесс может превышать 100% CPU, если использует несколько ядер.",
    ),
  )}
{:else if kind === "memory"}
  <div>
    <p class="text-3xl font-semibold tracking-tight tabular-nums">
      {formatBytes(stats.memory_used)}
    </p>
    <p class="mt-1 text-sm text-muted-foreground">
      {t("ОЗУ занята · {percent} из {total}", {
        percent: percent(memory),
        total: formatBytes(stats.memory_total),
      })}
    </p>
  </div>
  <ResourceTrend
    {history}
    metric="memory"
    label={t("Загрузка памяти")}
    expanded
    {isFrozen}
    {unavailable}
  />
  {@render facts([
    [t("Физическая память"), formatBytes(stats.memory_total)],
    [t("Занято"), formatBytes(stats.memory_used)],
    [t("Свободно"), formatBytes(stats.memory_free)],
    [t("Не выделено"), formatBytes(details.memory_unallocated)],
  ])}
  <Card.Root size="sm"
    ><Card.Header
      ><Card.Title class="text-sm">{t("Подкачка")}</Card.Title><Card.Description
        >{t(
          "Память, которую операционная система хранит на диске.",
        )}</Card.Description
      ></Card.Header
    ><Card.Content>
      {#if details.swap_total > 0}<div
          class="flex justify-between gap-3 text-sm"
        >
          <span class="tabular-nums"
            >{t("занято {value}", {
              value: formatBytes(details.swap_used),
            })}</span
          ><span class="text-muted-foreground"
            >{t("из {total}", { total: formatBytes(details.swap_total) })}</span
          >
        </div>
        <Progress
          value={Math.min(100, (details.swap_used / details.swap_total) * 100)}
          aria-label={t("Использование подкачки")}
          style="--primary:var(--chart-3)"
        />{:else}<p class="text-sm text-muted-foreground">
          {t("Файл подкачки сейчас не выделен.")}
        </p>{/if}
    </Card.Content></Card.Root
  >
  {@render note(
    t(
      "Свободно: общий объём ОЗУ за вычетом занятой, как в обзоре. Не выделено: число свободных страниц по данным операционной системы. Эти значения могут пересекаться. Одно использование подкачки не показывает нехватку памяти.",
    ),
  )}
{:else if kind === "storage"}
  {#if volume}
    <div class="space-y-2">
      <label for="resource-volume" class="text-sm font-medium">{t("Том")}</label
      ><NativeSelect.Root
        id="resource-volume"
        value={volume.mount}
        onchange={(event) => (volumeMount = event.currentTarget.value)}
        class="w-full min-w-0"
        title={volume.mount}
        >{#each details.volumes as item}<option value={item.mount}
            >{item.mount} · {item.name || t("Том")}</option
          >{/each}</NativeSelect.Root
      >
    </div>
    <div>
      <h3 class="break-words text-lg font-semibold">
        {volume.name || t("Том")}
      </h3>
      <p class="mt-1 break-all text-xs text-muted-foreground" data-selectable>
        {volume.mount}
      </p>
    </div>
    <Card.Root size="sm"
      ><Card.Content
        ><div>
          <p class="text-3xl font-semibold tracking-tight tabular-nums">
            {volume.total > 0 ? formatBytes(volume.available) : t("Недоступно")}
          </p>
          <p class="mt-1 text-sm text-muted-foreground">
            {t("Доступно на этом томе")}
          </p>
        </div>
        <Progress
          value={volumeUsage}
          aria-label={t("Занятая ёмкость выбранного тома")}
          aria-valuetext={percent(volumeUsage)}
          style="--primary:var(--chart-4)"
        />
        <div class="flex justify-between text-xs text-muted-foreground">
          <span>{t("занято {value}", { value: percent(volumeUsage) })}</span
          ><span
            >{volumeUsage === null
              ? ""
              : t("доступно {percent}%", {
                  percent: (100 - volumeUsage).toFixed(1),
                })}</span
          >
        </div></Card.Content
      ></Card.Root
    >
    {@render facts([
      [
        t("Ёмкость"),
        volume.total > 0 ? formatBytes(volume.total) : t("Недоступно"),
      ],
      [
        t("Занято"),
        volume.total > 0
          ? formatBytes(Math.max(0, volume.total - volume.available))
          : t("Недоступно"),
      ],
      [t("Файловая система"), volume.file_system || t("Недоступно")],
      [
        t("Доступ"),
        volume.read_only ? t("Только чтение") : t("Чтение и запись"),
      ],
    ])}
    {@render note(
      t(
        "Это показания ёмкости файловой системы, а не сканирование файлов и папок. Тома могут делить общий физический пул хранения, особенно в APFS, поэтому сумма их ёмкостей может учитывать одно и то же место несколько раз.",
      ),
    )}
  {:else}<div class="space-y-3 py-6">
      <HardDrive class="size-8 text-muted-foreground" />
      <h3 class="font-semibold">{t("Тома не найдены")}</h3>
      <p class="text-sm text-muted-foreground">
        {t(
          "Сведения о подключённых томах недоступны в текущих показаниях системы.",
        )}
      </p>
    </div>{/if}
{:else if kind === "system"}
  <div>
    <h3 class="break-words text-lg font-semibold">
      {identity.os_version ?? t("Операционная система недоступна")}
    </h3>
    <p class="mt-1 text-sm text-muted-foreground">{identity.architecture}</p>
  </div>
  {@render facts([
    [t("Время работы"), formatUptime(stats.uptime)],
    [t("Ядро"), identity.kernel_version ?? t("Недоступно")],
    [t("Архитектура"), identity.architecture],
    [t("Процессор"), identity.cpu_model ?? t("Недоступно")],
    [t("Логические процессоры"), String(stats.cpu_usage.length)],
  ])}
  <Card.Root size="sm"
    ><Card.Header
      ><Card.Title class="text-sm">{t("Средняя нагрузка")}</Card.Title
      ><Card.Description
        >{t("Выполняемые и ожидающие задачи за период.")}</Card.Description
      ></Card.Header
    ><Card.Content>
      {#if identity.platform !== "windows"}<dl class="grid grid-cols-3 gap-3">
          {#each stats.load_avg as value, index}<div>
              <dt class="text-xs text-muted-foreground">
                {tn(LOAD_MINUTES[index], "{n} минута|{n} минуты|{n} минут")}
              </dt>
              <dd class="mt-1 text-xl font-semibold tabular-nums">
                {Number.isFinite(value) ? value.toFixed(2) : t("Недоступно")}
              </dd>
            </div>{/each}
        </dl>{:else}<p class="text-sm text-muted-foreground">
          {t("В Windows средняя нагрузка не предоставляется.")}
        </p>{/if}
    </Card.Content></Card.Root
  >
  <Temperatures {isFrozen} />
  {@render note(
    t(
      "Нагрузка не равна проценту CPU. Сравнивайте её динамику на этом компьютере вместе с загрузкой CPU. Время работы отсчитывается с запуска операционной системы, а не с открытия Task Manager.",
    ),
  )}
{:else if kind === "network"}
  <Card.Root size="sm"
    ><Card.Content class="grid grid-cols-2 gap-4"
      >{#each [{ label: t("Получено"), value: stats.network_rx_bytes, icon: ArrowDown, color: "var(--chart-1)" }, { label: t("Отправлено"), value: stats.network_tx_bytes, icon: ArrowUp, color: "var(--chart-4)" }] as metric}<div
          class="min-w-0"
        >
          <p class="flex items-center gap-1.5 text-xs text-muted-foreground">
            <metric.icon
              class="size-3"
              style={`color:${metric.color}`}
            />{metric.label}
          </p>
          <p class="mt-1 break-words text-xl font-semibold tabular-nums">
            {rate(metric.value)}
          </p>
        </div>{/each}</Card.Content
    ></Card.Root
  >
  <ResourceTrend
    {history}
    metric="network"
    label={t("Приём и отправка по сети")}
    expanded
    {isFrozen}
    {unavailable}
  />
  <section class="space-y-3" aria-label={t("Сетевые интерфейсы")}>
    <div class="flex items-center justify-between gap-2">
      <h3 class="text-sm font-medium">{t("Интерфейсы")}</h3>
      <span class="text-xs text-muted-foreground"
        >{t("{shown} из {total}", {
          shown: interfaces.length,
          total: details.interfaces.length,
        })}</span
      >
    </div>
    <Input
      type="search"
      placeholder={t("Поиск по всем интерфейсам…")}
      aria-label={t("Найти сетевой интерфейс")}
      bind:value={interfaceSearch}
    />
    <div class="flex items-center gap-2">
      <Checkbox
        id="include-unused-interfaces"
        checked={includeUnused}
        onCheckedChange={(value) => (includeUnused = value === true)}
      /><Label
        for="include-unused-interfaces"
        class="text-xs font-normal text-muted-foreground"
        >{t("Показывать неиспользуемые интерфейсы")}</Label
      >
    </div>
    {#each interfaces as item (item.name)}<Card.Root size="sm" class="gap-3"
        ><Card.Header
          ><Card.Title class="break-all font-mono text-sm"
            >{item.name}</Card.Title
          >{#if !item.counted}<Card.Description class="text-xs"
              >{t(
                "Не входит в общий итог: петля или туннель VPN повторяют трафик основного подключения",
              )}</Card.Description
            >{/if}</Card.Header
        ><Card.Content
          ><div class="grid grid-cols-2 gap-4">
            <div>
              <p class="text-xs text-muted-foreground">{t("↓ Получено /с")}</p>
              <p class="mt-1 text-sm font-medium tabular-nums">
                {rate(item.received)}
              </p>
            </div>
            <div>
              <p class="text-xs text-muted-foreground">
                {t("↑ Отправлено /с")}
              </p>
              <p class="mt-1 text-sm font-medium tabular-nums">
                {rate(item.sent)}
              </p>
            </div>
          </div>
          <dl
            class="grid grid-cols-2 gap-4 border-t border-border pt-2 text-xs"
          >
            <div>
              <dt class="text-muted-foreground">{t("Всего получено")}</dt>
              <dd class="mt-1 tabular-nums">
                {formatBytes(item.received_total)}
              </dd>
            </div>
            <div>
              <dt class="text-muted-foreground">{t("Всего отправлено")}</dt>
              <dd class="mt-1 tabular-nums">{formatBytes(item.sent_total)}</dd>
            </div>
          </dl></Card.Content
        ></Card.Root
      >{:else}<div
        class="rounded-lg border border-dashed border-border p-5 text-sm text-muted-foreground"
      >
        <Network class="mb-2 size-5" />
        <p>
          {interfaceSearch.trim()
            ? t("Нет интерфейсов, подходящих под поиск.")
            : details.interfaces.length
              ? t("Нет интерфейсов с зафиксированным трафиком.")
              : t("Сетевые интерфейсы не обнаружены.")}
        </p>
        {#if interfaceSearch}<Button
            variant="link"
            size="sm"
            class="mt-2 px-0"
            onclick={() => (interfaceSearch = "")}>{t("Очистить поиск")}</Button
          >{/if}
        {#if !interfaceSearch.trim() && details.interfaces.length && !includeUnused}<Button
            variant="link"
            size="sm"
            class="mt-2 px-0"
            onclick={() => (includeUnused = true)}
            >{t("Показать все интерфейсы")}</Button
          >{/if}
      </div>{/each}
  </section>
  {@render note(
    t(
      "Скорость считается по общему интервалу опроса. Итоги берутся из операционной системы и могут сбрасываться при перезапуске интерфейса. В общий итог входят только реальные подключения: loopback (lo0) и туннели VPN (utun, ipsec) не считаются, потому что повторяют уже учтённый трафик. Это не тест скорости интернета.",
    ),
  )}
{/if}
