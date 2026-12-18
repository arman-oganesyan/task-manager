<script lang="ts">
  import { invoke } from "@tauri-apps/api/core";
  import { onDestroy } from "svelte";
  import { formatBytes } from "$lib/utils";
  import { Button } from "$lib/components/ui/button/index.js";
  import { Badge } from "$lib/components/ui/badge/index.js";
  import * as AlertDialog from "$lib/components/ui/alert-dialog/index.js";
  import {
    Pause,
    Play,
    Square,
    Skull,
    Download,
    Globe,
    FileText,
    Brain,
    LoaderCircle,
    FolderOpen,
    ArrowDownToLine,
    ArrowUpFromLine,
    ChevronDown,
    AppWindow,
    Gauge,
    Activity as ActivityIcon,
  } from "@lucide/svelte";

  type OpenFile = {
    path: string;
    kind: "download" | "model" | "document" | "data" | "temp";
    access: "read" | "write" | "both";
    size: number | null;
    growth: number | null;
  };
  type Remote = {
    host: string;
    address: string;
    service: string | null;
    connections: number;
    rx_rate: number;
    tx_rate: number;
    rx_total: number;
    tx_total: number;
    peer: { pid: number; name: string } | null;
    incoming: boolean;
    note: string | null;
  };
  type ModelEntry = {
    id: string;
    loaded: boolean | null;
    size: number | null;
    kind: string | null;
    detail: string | null;
  };
  type ModelServer = {
    kind: string;
    address: string;
    version: string | null;
    models: ModelEntry[];
    memory_used: number | null;
    memory_limit: number | null;
    active: number | null;
    waiting: number | null;
    requests_per_min: number | null;
    tokens_per_sec: number | null;
    total_requests: number | null;
    can_unload: boolean;
    note: string | null;
  };
  type LoadedModel = {
    name: string;
    repo: string | null;
    base_model: string | null;
    description: string | null;
    task: string | null;
    format: string;
    architecture: string | null;
    size_label: string | null;
    parameters: number | null;
    precision: string | null;
    quantized: boolean;
    context: number | null;
    layers: number | null;
    experts: number | null;
    experts_active: number | null;
    license: string | null;
    path: string;
    disk_size: number;
    files_total: number;
    files_open: number;
    open_paths: string[];
    source: "open" | "earlier" | "command" | "env" | "code";
    source_detail: string | null;
  };
  type Activity = {
    alive: boolean;
    own: boolean;
    stopped: boolean;
    has_tty: boolean;
    protected: boolean;
    cwd: string | null;
    files: OpenFile[];
    hidden_files: number;
    remotes: Remote[];
    listening: string[];
    rx_rate: number;
    tx_rate: number;
    measured: boolean;
    server: ModelServer | null;
    models: LoadedModel[];
    browser: { name: string; bundle_id: string } | null;
    notes: string[];
    needs_helper: boolean;
  };
  type Tab = {
    id: number | null;
    window: number;
    active: boolean;
    title: string;
    url: string;
  };
  type TabMetrics = {
    id: number;
    heap: number | null;
    video: boolean;
    audio: boolean;
    hidden: boolean;
    silent: boolean;
  };
  type Action = "pause" | "resume" | "quit" | "kill";

  let {
    pid,
    startTime,
    name,
    active = true,
  }: {
    pid: number;
    startTime: number;
    name: string;
    active?: boolean;
  } = $props();

  const PERIOD = 3000;
  let activity = $state<Activity | null>(null);
  let error = $state("");
  let message = $state("");
  let busy = $state(false);
  let confirm = $state<
    | { kind: "action"; action: Action }
    | { kind: "unload"; model: string }
    | null
  >(null);
  let showData = $state(false);
  let showAllRemotes = $state(false);
  let tabs = $state<Tab[] | null>(null);
  let tabsError = $state("");
  let tabsLoading = $state(false);
  let showAllTabs = $state(false);
  let helperBusy = $state(false);
  let helperError = $state("");

  async function installHelper() {
    helperBusy = true;
    helperError = "";
    try {
      await invoke("install_helper");
      clearTimeout(timer);
      void load(generation);
    } catch (e) {
      helperError = String(e);
    } finally {
      helperBusy = false;
    }
  }
  let metrics = $state<Map<number, TabMetrics> | null>(null);
  let measuring = $state(false);
  let measureError = $state("");
  let measuredAt = $state(0);
  let browserBusy = $state(false);
  let browserMessage = $state("");
  // Set once the user let macOS grant access, so later cards load tabs at once.
  const tabsKey = (bundle: string) => `task-manager.browser-tabs.${bundle}`;
  let timer: ReturnType<typeof setTimeout> | undefined;
  let generation = 0;

  async function load(current: number) {
    try {
      // A reading normally takes about a second; never wait forever.
      let timeout: ReturnType<typeof setTimeout> | undefined;
      const reply = await Promise.race([
        invoke<Activity>("process_activity", { pid, startTime }),
        new Promise<never>((_, reject) => {
          timeout = setTimeout(
            () =>
              reject(
                "Процесс не ответил за 15 секунд (возможно, система занята или не хватает памяти). Пробую ещё раз.",
              ),
            15000,
          );
        }),
      ]).finally(() => clearTimeout(timeout));
      if (current !== generation) return;
      activity = reply;
      error = "";
      const bundle = reply.browser?.bundle_id;
      if (
        bundle &&
        tabs === null &&
        !tabsLoading &&
        !tabsError &&
        localStorage.getItem(tabsKey(bundle)) === "1"
      )
        void loadTabs(bundle);
    } catch (e) {
      if (current !== generation) return;
      error = String(e);
    } finally {
      if (current === generation && activity?.alive !== false)
        timer = setTimeout(() => load(current), PERIOD);
    }
  }

  $effect(() => {
    // Re-read from scratch whenever the card switches to another process.
    void pid;
    void startTime;
    const current = ++generation;
    clearTimeout(timer);
    activity = null;
    message = "";
    error = "";
    tabs = null;
    tabsError = "";
    showAllTabs = false;
    metrics = null;
    measureError = "";
    browserMessage = "";
    if (active) load(current);
    return () => {
      generation++;
      clearTimeout(timer);
    };
  });
  onDestroy(() => clearTimeout(timer));

  function refreshSoon() {
    const current = ++generation;
    clearTimeout(timer);
    timer = setTimeout(() => load(current), 400);
  }

  async function control(action: Action) {
    busy = true;
    try {
      message = await invoke<string>("process_control", {
        pid,
        startTime,
        action,
      });
      error = "";
    } catch (e) {
      error = String(e);
    } finally {
      busy = false;
      confirm = null;
      refreshSoon();
    }
  }

  async function loadTabs(bundle: string) {
    const current = generation;
    tabsLoading = true;
    try {
      const reply = await invoke<Tab[]>("browser_tabs", { bundleId: bundle });
      if (current !== generation) return;
      tabs = reply;
      tabsError = "";
      localStorage.setItem(tabsKey(bundle), "1");
    } catch (e) {
      if (current !== generation) return;
      tabsError = String(e);
      localStorage.removeItem(tabsKey(bundle));
    } finally {
      if (current === generation) tabsLoading = false;
    }
  }

  async function measureTabs(bundle: string) {
    const current = generation;
    measuring = true;
    measureError = "";
    try {
      // Fresh list first, so closed tabs are not measured and new ones are.
      await loadTabs(bundle);
      if (current !== generation || !tabs) return;
      const ids = tabs
        .map((t) => t.id)
        .filter((id): id is number => id != null);
      const reply = await invoke<{
        tabs: TabMetrics[];
        blocked: string | null;
      }>("browser_tab_metrics", { bundleId: bundle, ids });
      if (current !== generation) return;
      if (reply.blocked) measureError = reply.blocked;
      else {
        metrics = new Map(reply.tabs.map((m) => [m.id, m]));
        measuredAt = Date.now();
      }
    } catch (e) {
      if (current === generation) measureError = String(e);
    } finally {
      if (current === generation) measuring = false;
    }
  }

  async function openTaskManager(bundle: string) {
    browserBusy = true;
    try {
      browserMessage = await invoke<string>("browser_task_manager", {
        bundleId: bundle,
      });
      measureError = "";
    } catch (e) {
      browserMessage = "";
      measureError = String(e);
    } finally {
      browserBusy = false;
    }
  }

  function tabLoad(m: TabMetrics | undefined) {
    if (!m) return 0;
    // Video on screen keeps the GPU busy; then sound, then page memory.
    return (
      (m.video && !m.hidden ? 4e12 : 0) +
      (m.video ? 2e12 : 0) +
      (m.audio ? 1e12 : 0) +
      (m.heap ?? 0)
    );
  }

  function hostOf(url: string) {
    try {
      const parsed = new URL(url);
      return parsed.host || parsed.protocol.replace(":", "");
    } catch {
      return url;
    }
  }

  async function unload(model: string) {
    busy = true;
    try {
      message = await invoke<string>("model_unload", {
        pid,
        startTime,
        model,
      });
      error = "";
    } catch (e) {
      error = String(e);
    } finally {
      busy = false;
      confirm = null;
      refreshSoon();
    }
  }

  const rate = (v: number) => `${formatBytes(v)}/с`;
  const fileName = (path: string) => path.split("/").pop() || path;
  const folderOf = (path: string) => {
    const home = path.match(/^\/Users\/[^/]+/)?.[0];
    const dir = path.slice(0, path.lastIndexOf("/")) || "/";
    return home ? dir.replace(home, "~") : dir;
  };

  const writing = $derived(
    activity?.files.filter(
      (f) =>
        f.kind === "download" || (f.access !== "read" && (f.growth ?? 0) > 0),
    ) ?? [],
  );
  // Weight files of a described model are shown in its block, not one by one.
  const describedPaths = $derived(
    new Set(activity?.models.flatMap((m) => m.open_paths) ?? []),
  );
  const models = $derived(
    activity?.files.filter(
      (f) =>
        f.kind === "model" &&
        !writing.includes(f) &&
        !describedPaths.has(f.path),
    ) ?? [],
  );

  function tokens(n: number) {
    const short =
      n >= 1024 && n % 1024 === 0
        ? n >= 1048576 && n % 1048576 === 0
          ? `${n / 1048576}M`
          : `${n / 1024}K`
        : null;
    return `${n.toLocaleString("ru-RU")} токенов${short ? ` (${short})` : ""}`;
  }
  function billions(n: number) {
    return n >= 1e9
      ? `≈${(n / 1e9).toFixed(n >= 1e10 ? 0 : 1)} млрд параметров`
      : `≈${Math.round(n / 1e6)} млн параметров`;
  }
  function modelState(m: LoadedModel) {
    switch (m.source) {
      case "open":
        return m.files_total > 1
          ? `читает веса: открыто частей ${m.files_open} из ${m.files_total}`
          : "файл весов открыт";
      case "earlier":
        return "веса прочитаны, файлы закрыты: модель в памяти процесса";
      case "command":
        return "указана в команде запуска; файлы весов сейчас не открыты";
      case "env":
        return `указана в переменной ${m.source_detail ?? "окружения"}; файлы весов сейчас не открыты`;
      default:
        return `указана в коде программы (${m.source_detail ?? "скрипт"}); загружена ли она сейчас, по файлам не видно: смотрите, сколько памяти занимает процесс`;
    }
  }
  const documents = $derived(
    activity?.files.filter(
      (f) => f.kind === "document" && !writing.includes(f),
    ) ?? [],
  );
  const data = $derived(
    activity?.files.filter(
      (f) => (f.kind === "data" || f.kind === "temp") && !writing.includes(f),
    ) ?? [],
  );
  const remotes = $derived(
    showAllRemotes
      ? (activity?.remotes ?? [])
      : (activity?.remotes ?? []).slice(0, 8),
  );
  const sortedTabs = $derived(
    !tabs
      ? []
      : metrics
        ? [...tabs].sort(
            (a, b) =>
              tabLoad(metrics?.get(b.id ?? -1)) -
              tabLoad(metrics?.get(a.id ?? -1)),
          )
        : [...tabs.filter((t) => t.active), ...tabs.filter((t) => !t.active)],
  );
  const heaviestHeap = $derived(
    metrics ? Math.max(1, ...[...metrics.values()].map((m) => m.heap ?? 0)) : 1,
  );
  const shownTabs = $derived(
    showAllTabs ? sortedTabs : sortedTabs.slice(0, 12),
  );
  const loadedModels = $derived(
    activity?.server?.models.filter((m) => m.loaded) ?? [],
  );
  const otherModels = $derived(
    activity?.server?.models.filter((m) => !m.loaded) ?? [],
  );

  const ACTION_TEXT: Record<
    Action,
    { title: string; text: string; button: string }
  > = {
    pause: {
      title: "Приостановить процесс?",
      text: "Процесс и его дочерние процессы остановятся: перестанут занимать процессор и видеокарту, но память останется занятой. Сетевые соединения могут оборваться по таймауту.",
      button: "Приостановить",
    },
    resume: {
      title: "Продолжить работу?",
      text: "Процесс и его дочерние процессы продолжат с того места, где остановились.",
      button: "Продолжить",
    },
    quit: {
      title: "Завершить процесс?",
      text: "Процессу отправляется просьба завершиться. Обычно программа успевает закрыться сама, но несохранённые данные могут пропасть.",
      button: "Завершить",
    },
    kill: {
      title: "Завершить принудительно?",
      text: "Процесс будет остановлен немедленно, без возможности сохранить данные. Используйте, если обычное завершение не помогло.",
      button: "Завершить принудительно",
    },
  };
</script>

<section class="space-y-4" aria-label="Что делает процесс">
  <div class="flex flex-wrap items-center gap-2">
    {#if activity?.stopped}<Badge variant="secondary">На паузе</Badge>{/if}
    {#if activity && activity.alive && !activity.protected && activity.own}
      {#if activity.stopped}<Button
          size="sm"
          variant="outline"
          disabled={busy}
          onclick={() => control("resume")}><Play />Продолжить</Button
        >{:else}<Button
          size="sm"
          variant="outline"
          disabled={busy || activity.has_tty}
          title={activity.has_tty
            ? "Запущен в терминале: поставьте на паузу там, клавишами Ctrl+Z"
            : "Остановить процесс, не завершая его"}
          onclick={() => (confirm = { kind: "action", action: "pause" })}
          ><Pause />Приостановить</Button
        >{/if}
      <Button
        size="sm"
        variant="outline"
        disabled={busy}
        onclick={() => (confirm = { kind: "action", action: "quit" })}
        ><Square />Завершить</Button
      >
      <Button
        size="sm"
        variant="ghost"
        class="text-destructive"
        disabled={busy}
        onclick={() => (confirm = { kind: "action", action: "kill" })}
        ><Skull />Принудительно</Button
      >
    {:else if activity?.protected}<p class="text-xs text-muted-foreground">
        Этот процесс нужен macOS или самому Task Manager, поэтому кнопок
        управления нет.
      </p>{:else if activity && !activity.own && activity.alive}<p
        class="text-xs text-muted-foreground"
      >
        Процесс другого пользователя: управлять им можно только с правами
        администратора.
      </p>{/if}
  </div>

  {#if message}<p class="rounded-md bg-muted px-3 py-2 text-xs">
      {message}
    </p>{/if}
  {#if error}<p
      class="rounded-md border border-destructive/40 px-3 py-2 text-xs text-destructive"
    >
      {error}
    </p>{/if}

  {#if !activity}<p
      class="flex items-center gap-2 py-2 text-sm text-muted-foreground"
    >
      <LoaderCircle class="size-4 animate-spin" />Смотрю, чем занят процесс…
    </p>{:else if !activity.alive}<p class="text-sm text-muted-foreground">
      Процесс уже завершился.
    </p>{:else}
    {#each activity.notes as note}<p
        class="rounded-md border border-dashed border-border px-3 py-2 text-xs text-muted-foreground"
      >
        {note}
      </p>{/each}
    {#if activity.needs_helper}<div class="space-y-1.5">
        <Button
          size="sm"
          variant="outline"
          disabled={helperBusy}
          onclick={installHelper}
          >{#if helperBusy}<LoaderCircle class="animate-spin" />{/if}Дать доступ
          к системным процессам</Button
        >
        <p class="text-[11px] text-muted-foreground">
          Установит помощника с правами администратора, который только читает:
          открытые файлы и сеть процессов других пользователей. Ничего не
          завершает и не меняет. macOS попросит пароль администратора, удалить
          помощника можно в настройках.
        </p>
        {#if helperError}<p class="text-xs text-destructive">
            {helperError}
          </p>{/if}
      </div>{/if}

    {#if activity.server}{@const server = activity.server}
      <div class="space-y-3 rounded-lg border border-border p-3">
        <div class="flex items-center gap-2">
          <Brain class="size-4 text-primary" />
          <h4 class="text-sm font-semibold">Модели: {server.kind}</h4>
          <span class="ml-auto text-[11px] text-muted-foreground"
            >{server.address}{server.version
              ? ` · версия ${server.version}`
              : ""}</span
          >
        </div>
        {#if server.memory_used != null || server.active != null || server.requests_per_min != null}<div
            class="grid grid-cols-2 gap-x-4 gap-y-2 text-xs sm:grid-cols-4"
          >
            {#if server.memory_used != null}<div>
                <p class="text-muted-foreground">Память моделей</p>
                <p class="font-medium tabular-nums">
                  {formatBytes(server.memory_used)}{server.memory_limit
                    ? ` из ${formatBytes(server.memory_limit)}`
                    : ""}
                </p>
              </div>{/if}
            {#if server.active != null}<div>
                <p class="text-muted-foreground">Обрабатывает сейчас</p>
                <p class="font-medium tabular-nums">
                  {server.active} запр.{server.waiting
                    ? ` · в очереди ${server.waiting}`
                    : ""}
                </p>
              </div>{/if}
            {#if server.requests_per_min != null}<div>
                <p class="text-muted-foreground">Запросов в минуту</p>
                <p class="font-medium tabular-nums">
                  {server.requests_per_min.toFixed(
                    server.requests_per_min < 10 ? 1 : 0,
                  )}
                </p>
              </div>{/if}
            {#if server.tokens_per_sec != null}<div>
                <p class="text-muted-foreground">Генерирует</p>
                <p class="font-medium tabular-nums">
                  {server.tokens_per_sec.toFixed(0)} ток./с
                </p>
              </div>{/if}
          </div>{/if}
        {#if server.note}<p class="text-xs text-muted-foreground">
            {server.note}
          </p>{/if}
        {#if loadedModels.length}<ul class="space-y-1">
            {#each loadedModels as model (model.id)}<li
                class="flex items-center gap-2 rounded-md bg-muted/50 px-2 py-1.5"
              >
                <span class="size-2 shrink-0 rounded-full bg-green-500"></span>
                <div class="min-w-0 flex-1">
                  <p class="truncate text-sm font-medium" data-selectable>
                    {model.id}
                  </p>
                  <p class="text-[11px] text-muted-foreground">
                    {[
                      "загружена",
                      model.kind,
                      model.size ? formatBytes(model.size) : null,
                      model.detail,
                    ]
                      .filter(Boolean)
                      .join(" · ")}
                  </p>
                </div>
                {#if server.can_unload}<Button
                    size="xs"
                    variant="outline"
                    disabled={busy}
                    onclick={() =>
                      (confirm = { kind: "unload", model: model.id })}
                    >Выгрузить</Button
                  >{/if}
              </li>{/each}
          </ul>{:else if server.models.some((m) => m.loaded === false)}<p
            class="text-xs text-muted-foreground"
          >
            Сейчас ни одна модель не загружена.
          </p>{/if}
        {#if otherModels.length}<details class="text-xs">
            <summary class="cursor-pointer text-muted-foreground"
              >{server.models.some((m) => m.loaded === null)
                ? "Модели, которые отдаёт сервер"
                : "Установлены, но не загружены"} ({otherModels.length})</summary
            >
            <ul class="mt-1 space-y-0.5 pl-2">
              {#each otherModels as model (model.id)}<li data-selectable>
                  {model.id}<span class="text-muted-foreground"
                    >{model.kind ? ` · ${model.kind}` : ""}{model.size
                      ? ` · ${formatBytes(model.size)}`
                      : ""}</span
                  >
                </li>{/each}
            </ul>
          </details>{/if}
        <p class="text-[11px] text-muted-foreground">
          Тексты запросов сервер не сообщает: видно только, какие модели
          работают и сколько.
        </p>
      </div>{/if}

    {#each activity.models as model (model.path)}<div
        class="space-y-2 rounded-lg border border-border p-3"
      >
        <div class="flex items-start gap-2">
          <Brain class="mt-0.5 size-4 shrink-0 text-primary" />
          <div class="min-w-0 flex-1">
            <h4 class="text-sm font-semibold break-words" data-selectable>
              {model.name}
            </h4>
            {#if model.task}<p class="text-xs text-muted-foreground">
                {model.task}
              </p>{/if}
          </div>
        </div>
        <div class="flex flex-wrap gap-1.5">
          {#if model.size_label}<Badge variant="secondary"
              >{model.size_label}</Badge
            >{:else if model.parameters}<Badge variant="secondary"
              >{billions(model.parameters)}</Badge
            >{/if}
          {#if model.precision}<Badge
              variant={model.quantized ? "default" : "outline"}
              >{model.quantized ? "квантизация: " : ""}{model.precision}</Badge
            >{/if}
          <Badge variant="outline">{model.format}</Badge>
        </div>
        {#if model.description}<p
            class="text-xs leading-snug text-muted-foreground"
            data-selectable
          >
            {model.description}
          </p>{/if}
        <dl class="grid grid-cols-[auto_1fr] gap-x-3 gap-y-0.5 text-xs">
          {#if model.base_model}<dt class="text-muted-foreground">Основа</dt>
            <dd class="min-w-0 break-words" data-selectable>
              {model.base_model}
            </dd>{/if}
          {#if model.repo && model.repo !== model.name}<dt
              class="text-muted-foreground"
            >
              Репозиторий
            </dt>
            <dd class="min-w-0 break-words" data-selectable>
              {model.repo}
            </dd>{/if}
          {#if model.architecture}<dt class="text-muted-foreground">
              Архитектура
            </dt>
            <dd class="min-w-0 break-words" data-selectable>
              {model.architecture}
            </dd>{/if}
          {#if model.experts}<dt class="text-muted-foreground">Эксперты</dt>
            <dd>
              {model.experts}{model.experts_active
                ? `, на каждый токен работают ${model.experts_active}`
                : ""}
            </dd>{/if}
          {#if model.layers}<dt class="text-muted-foreground">Слоёв</dt>
            <dd>{model.layers}</dd>{/if}
          {#if model.context}<dt class="text-muted-foreground">Контекст</dt>
            <dd>до {tokens(model.context)}</dd>{/if}
          {#if model.license}<dt class="text-muted-foreground">Лицензия</dt>
            <dd>{model.license}</dd>{/if}
          {#if model.disk_size}<dt class="text-muted-foreground">На диске</dt>
            <dd>
              {formatBytes(model.disk_size)}{model.files_total > 1
                ? ` в ${model.files_total} файлах`
                : ""}
            </dd>{/if}
          <dt class="text-muted-foreground">Сейчас</dt>
          <dd>{modelState(model)}</dd>
        </dl>
        <p
          class="truncate font-mono text-[11px] text-muted-foreground"
          title={model.path}
          data-selectable
        >
          {folderOf(model.path + "/x")}
        </p>
      </div>{/each}

    {#if activity.browser}{@const browser = activity.browser}
      <div class="space-y-2 rounded-lg border border-border p-3">
        <div class="flex items-center gap-2">
          <AppWindow class="size-4 text-primary" />
          <h4 class="text-sm font-semibold">Вкладки {browser.name}</h4>
          {#if tabs}<span class="text-xs text-muted-foreground"
              >{tabs.length}</span
            >{/if}
          {#if tabs || tabsError}<Button
              size="xs"
              variant="ghost"
              class="ml-auto"
              disabled={tabsLoading}
              onclick={() => loadTabs(browser.bundle_id)}
              >{#if tabsLoading}<LoaderCircle
                  class="animate-spin"
                />{/if}Обновить</Button
            >{/if}
        </div>
        <p class="text-xs text-muted-foreground">
          {browser.name} не сообщает другим программам, сколько процессора и видеокарты
          берёт каждая вкладка: точные цифры есть только в его
          {browser.name.startsWith("Safari")
            ? "процессах в «Мониторинге системы»"
            : "собственном диспетчере задач"}.
          {browser.name.startsWith("Safari")
            ? ""
            : "«Замерить вкладки» спрашивает сами страницы: сколько памяти держат их скрипты и что сейчас играет."}
        </p>
        <div class="flex flex-wrap gap-2">
          <Button
            size="sm"
            variant="outline"
            disabled={browserBusy}
            onclick={() => openTaskManager(browser.bundle_id)}
            >{#if browserBusy}<LoaderCircle class="animate-spin" />{:else}<Gauge
              />{/if}{browser.name.startsWith("Safari")
              ? "Открыть «Мониторинг системы»"
              : `Диспетчер задач ${browser.name}`}</Button
          >
          {#if !browser.name.startsWith("Safari")}<Button
              size="sm"
              variant="outline"
              disabled={measuring}
              onclick={() => measureTabs(browser.bundle_id)}
              >{#if measuring}<LoaderCircle
                  class="animate-spin"
                />{:else}<ActivityIcon />{/if}{metrics
                ? "Замерить ещё раз"
                : "Замерить вкладки"}</Button
            >{/if}
        </div>
        {#if browserMessage}<p class="text-xs text-muted-foreground">
            {browserMessage}
          </p>{/if}
        {#if measureError}<p class="text-xs text-destructive">
            {measureError}
          </p>{/if}
        {#if measuring}<p class="text-[11px] text-muted-foreground">
            Опрашиваю вкладки по одной, это займёт несколько секунд…
          </p>{/if}
        {#if tabsError}<p class="text-xs text-destructive">{tabsError}</p>{/if}
        {#if tabs === null}<Button
            size="sm"
            variant="outline"
            disabled={tabsLoading}
            onclick={() => loadTabs(browser.bundle_id)}
            >{#if tabsLoading}<LoaderCircle class="animate-spin" />{/if}Показать
            открытые вкладки</Button
          >
          <p class="text-[11px] text-muted-foreground">
            {tabsLoading
              ? "Если macOS спросит разрешение, нажмите «Разрешить»."
              : "В первый раз macOS спросит, можно ли Task Manager читать вкладки этого браузера."}
          </p>{:else if !tabs.length}<p class="text-xs text-muted-foreground">
            Открытых вкладок нет.
          </p>{:else}<ul class="space-y-1">
            {#each shownTabs as tab, i (i + tab.url)}{@const m = metrics?.get(
                tab.id ?? -1,
              )}
              <li
                class="relative overflow-hidden rounded-md px-2 py-1 {tab.active
                  ? 'bg-muted/60'
                  : ''}"
                title={tab.url}
              >
                {#if m?.heap}<div
                    class="absolute inset-y-0 left-0 bg-primary/10"
                    style={`width:${Math.max(2, (m.heap / heaviestHeap) * 100)}%`}
                    aria-hidden="true"
                  ></div>{/if}
                <div class="relative flex items-baseline justify-between gap-2">
                  <p class="min-w-0 truncate text-sm" data-selectable>
                    {tab.title || hostOf(tab.url) || "Без названия"}
                  </p>
                  {#if m?.heap}<span
                      class="shrink-0 text-xs tabular-nums text-muted-foreground"
                      >{formatBytes(m.heap)}</span
                    >{/if}
                </div>
                <p
                  class="relative flex flex-wrap items-center gap-x-1.5 text-[11px] text-muted-foreground"
                >
                  <span class="truncate"
                    >{hostOf(tab.url)}{tab.active
                      ? ` · открыта в окне ${tab.window}`
                      : ""}</span
                  >
                  {#if m?.video}<Badge
                      variant={m.hidden ? "secondary" : "default"}
                      class="h-4 px-1.5 text-[10px]"
                      >{m.hidden ? "видео в фоне" : "играет видео"}</Badge
                    >{/if}
                  {#if m?.audio}<Badge
                      variant="secondary"
                      class="h-4 px-1.5 text-[10px]">звук</Badge
                    >{/if}
                  {#if m && !m.silent && !m.video && !m.hidden}<span
                      >· на экране</span
                    >{/if}
                  {#if m?.silent}<span>· не ответила (спит или служебная)</span
                    >{/if}
                </p>
              </li>{/each}
          </ul>
          {#if sortedTabs.length > 12}<Button
              size="xs"
              variant="ghost"
              onclick={() => (showAllTabs = !showAllTabs)}
              >{showAllTabs
                ? "Свернуть"
                : `Показать все (${sortedTabs.length})`}</Button
            >{/if}
          {#if metrics}<p class="text-[11px] text-muted-foreground">
              Замер в {new Date(measuredAt).toLocaleTimeString()}. Память
              показана только для скриптов страницы, без картинок и видео. Видео
              внутри встроенных плееров с других сайтов не видно.
            </p>{/if}{/if}
      </div>{/if}

    {#if writing.length}<div class="space-y-1.5">
        <h4 class="flex items-center gap-2 text-sm font-semibold">
          <Download class="size-4" />Скачивает и записывает
        </h4>
        <ul class="space-y-1">
          {#each writing as file (file.path)}<li
              class="rounded-md bg-muted/50 px-2 py-1.5"
              title={file.path}
            >
              <div class="flex items-baseline justify-between gap-2">
                <span class="truncate text-sm font-medium" data-selectable
                  >{fileName(file.path)}</span
                >
                <span class="shrink-0 text-xs tabular-nums"
                  >{file.size != null ? formatBytes(file.size) : ""}{file.growth
                    ? ` · +${rate(file.growth)}`
                    : ""}</span
                >
              </div>
              <p class="truncate text-[11px] text-muted-foreground">
                {file.kind === "download"
                  ? "незаконченная загрузка"
                  : "файл растёт"} · {folderOf(file.path)}
              </p>
            </li>{/each}
        </ul>
      </div>{/if}

    <div class="space-y-1.5">
      <h4 class="flex items-center gap-2 text-sm font-semibold">
        <Globe class="size-4" />Сеть
        {#if activity.rx_rate + activity.tx_rate > 0}<span
            class="ml-auto text-xs font-normal tabular-nums text-muted-foreground"
            >↓ {rate(activity.rx_rate)} · ↑ {rate(activity.tx_rate)}</span
          >{/if}
      </h4>
      {#if activity.listening.length}<p class="text-xs text-muted-foreground">
          Принимает подключения на {activity.listening.join(", ")}
        </p>{/if}
      {#if remotes.length}<ul class="space-y-1">
          {#each remotes as remote (remote.address + (remote.peer?.pid ?? "") + remote.incoming)}<li
              class="flex items-start gap-2 rounded-md px-2 py-1"
            >
              {#if remote.incoming}<ArrowDownToLine
                  class="mt-0.5 size-3.5 shrink-0 text-muted-foreground"
                />{:else}<ArrowUpFromLine
                  class="mt-0.5 size-3.5 shrink-0 text-muted-foreground"
                />{/if}
              <div class="min-w-0 flex-1">
                <div class="flex items-baseline justify-between gap-2">
                  <span class="truncate text-sm" data-selectable
                    >{remote.peer
                      ? `${remote.incoming ? "Обращается" : "Обращается к"} ${remote.peer.name}`
                      : remote.host}</span
                  >
                  <span
                    class="shrink-0 text-xs tabular-nums text-muted-foreground"
                    >{remote.rx_rate + remote.tx_rate > 0
                      ? `↓ ${rate(remote.rx_rate)} · ↑ ${rate(remote.tx_rate)}`
                      : `всего ↓ ${formatBytes(remote.rx_total)} · ↑ ${formatBytes(remote.tx_total)}`}</span
                  >
                </div>
                <p class="truncate text-[11px] text-muted-foreground">
                  {[
                    remote.peer
                      ? `PID ${remote.peer.pid} · ${remote.address}`
                      : remote.host !==
                          remote.address.replace(/^\[|\]?:\d+$/g, "")
                        ? remote.address
                        : null,
                    remote.service,
                    remote.connections > 1
                      ? `соединений: ${remote.connections}`
                      : null,
                    remote.note,
                  ]
                    .filter(Boolean)
                    .join(" · ")}
                </p>
              </div>
            </li>{/each}
        </ul>
        {#if activity.remotes.length > 8}<Button
            size="xs"
            variant="ghost"
            onclick={() => (showAllRemotes = !showAllRemotes)}
            >{showAllRemotes
              ? "Свернуть"
              : `Показать все (${activity.remotes.length})`}</Button
          >{/if}
      {:else}<p class="text-xs text-muted-foreground">
          {activity.own || activity.remotes.length
            ? "Открытых сетевых соединений нет."
            : "Соединения этого процесса не видны без прав администратора."}
        </p>{/if}
    </div>

    {#if models.length || documents.length}<div class="space-y-1.5">
        <h4 class="flex items-center gap-2 text-sm font-semibold">
          <FileText class="size-4" />Открытые файлы
        </h4>
        <ul class="space-y-1">
          {#each [...models, ...documents] as file (file.path)}<li
              class="flex items-baseline justify-between gap-2 px-2"
              title={file.path}
            >
              <span class="min-w-0 truncate text-sm" data-selectable
                >{fileName(file.path)}<span
                  class="ml-2 text-[11px] text-muted-foreground"
                  >{file.kind === "model" ? "веса модели · " : ""}{folderOf(
                    file.path,
                  )}</span
                ></span
              >
              <span class="shrink-0 text-xs tabular-nums text-muted-foreground"
                >{file.access === "read" ? "" : "запись · "}{file.size != null
                  ? formatBytes(file.size)
                  : ""}</span
              >
            </li>{/each}
        </ul>
      </div>{/if}

    {#if data.length}<div>
        <button
          class="flex w-full items-center gap-2 text-left text-sm font-semibold"
          onclick={() => (showData = !showData)}
          ><FolderOpen class="size-4" />Служебные файлы программы<span
            class="font-normal text-muted-foreground">({data.length})</span
          ><ChevronDown
            class={`ml-auto size-4 transition-transform ${showData ? "rotate-180" : ""}`}
          /></button
        >
        {#if showData}<ul class="mt-1.5 space-y-0.5">
            {#each data as file (file.path)}<li
                class="flex items-baseline justify-between gap-2 px-2 text-xs"
                title={file.path}
              >
                <span class="min-w-0 truncate" data-selectable
                  >{folderOf(file.path)}/<span class="font-medium"
                    >{fileName(file.path)}</span
                  ></span
                >
                <span class="shrink-0 tabular-nums text-muted-foreground"
                  >{file.access === "read" ? "" : "запись · "}{file.size != null
                    ? formatBytes(file.size)
                    : ""}</span
                >
              </li>{/each}
          </ul>{/if}
      </div>{/if}

    <p class="text-[11px] text-muted-foreground">
      {activity.cwd && activity.cwd !== "/"
        ? `Рабочая папка: ${activity.cwd.replace(/^\/Users\/[^/]+/, "~")}. `
        : ""}{activity.hidden_files
        ? `Скрыто системных и программных файлов: ${activity.hidden_files}. `
        : ""}Обновляется каждые 3 секунды.
    </p>
  {/if}
</section>

<AlertDialog.Root
  open={confirm !== null}
  onOpenChange={(open) => {
    if (!open && !busy) confirm = null;
  }}
>
  <AlertDialog.Content>
    {#if confirm?.kind === "action"}{@const text = ACTION_TEXT[confirm.action]}
      <AlertDialog.Header>
        <AlertDialog.Title>{text.title}</AlertDialog.Title>
        <AlertDialog.Description
          >{name} (PID {pid}). {text.text}</AlertDialog.Description
        >
      </AlertDialog.Header>
      <AlertDialog.Footer>
        <AlertDialog.Cancel disabled={busy}>Отмена</AlertDialog.Cancel>
        <Button
          variant={confirm.action === "kill" || confirm.action === "quit"
            ? "destructive"
            : "default"}
          disabled={busy}
          onclick={() => confirm?.kind === "action" && control(confirm.action)}
          >{#if busy}<LoaderCircle
              class="animate-spin"
            />{/if}{text.button}</Button
        >
      </AlertDialog.Footer>
    {:else if confirm?.kind === "unload"}
      <AlertDialog.Header>
        <AlertDialog.Title>Выгрузить модель?</AlertDialog.Title>
        <AlertDialog.Description
          >{confirm.model} освободит память. Текущие запросы к ней будут прерваны;
          следующий запрос загрузит модель заново.</AlertDialog.Description
        >
      </AlertDialog.Header>
      <AlertDialog.Footer>
        <AlertDialog.Cancel disabled={busy}>Отмена</AlertDialog.Cancel>
        <Button
          disabled={busy}
          onclick={() => confirm?.kind === "unload" && unload(confirm.model)}
          >{#if busy}<LoaderCircle class="animate-spin" />{/if}Выгрузить</Button
        >
      </AlertDialog.Footer>
    {/if}
  </AlertDialog.Content>
</AlertDialog.Root>
