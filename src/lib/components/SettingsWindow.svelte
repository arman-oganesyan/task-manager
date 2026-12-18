<script lang="ts">
  import { onMount } from "svelte";
  import { invoke } from "@tauri-apps/api/core";
  import { emit, listen } from "@tauri-apps/api/event";
  import { settingsStore, settingsStatus } from "$lib/stores/settings";
  import { REFRESH_RATE_OPTIONS } from "$lib/constants";
  import ThemeGallery from "./ThemeGallery.svelte";
  import { Button } from "$lib/components/ui/button/index.js";
  import { Checkbox } from "$lib/components/ui/checkbox/index.js";
  import { Label } from "$lib/components/ui/label/index.js";
  import * as Card from "$lib/components/ui/card/index.js";
  import * as NativeSelect from "$lib/components/ui/native-select/index.js";
  import * as ToggleGroup from "$lib/components/ui/toggle-group/index.js";
  import { Settings2, Palette, ShieldCheck } from "@lucide/svelte";
  import { t } from "$lib/i18n";
  let pane = "general";
  let runtimeError = "";
  let analyticsConfigured = false;
  type HelperStatus = {
    installed: boolean;
    running: boolean;
    outdated: boolean;
  };
  let helper: HelperStatus | null = null;
  let helperBusy = false;
  let helperError = "";
  async function refreshHelper() {
    try {
      helper = await invoke<HelperStatus>("helper_status");
    } catch {
      helper = null;
    }
  }
  async function changeHelper(command: "install_helper" | "uninstall_helper") {
    helperBusy = true;
    helperError = "";
    try {
      await invoke(command);
    } catch (e) {
      helperError = String(e);
    } finally {
      helperBusy = false;
      await refreshHelper();
    }
  }
  $: rate = $settingsStore.behavior.refreshRate;
  $: options = REFRESH_RATE_OPTIONS.some((o) => o.value === rate)
    ? REFRESH_RATE_OPTIONS
    : [
        { value: rate, label: t("{seconds} с", { seconds: rate / 1000 }) },
        ...REFRESH_RATE_OPTIONS,
      ];
  function select(value: string) {
    if (!["general", "appearance", "privacy"].includes(value)) return;
    pane = value;
    try {
      localStorage.setItem("settings-pane", value);
    } catch {
      /* Session selection remains available. */
    }
  }
  function save(
    key:
      | "refreshRate"
      | "menuBarEnabled"
      | "keepRunning"
      | "usageAnalytics"
      | "language",
    value: number | boolean | string,
  ) {
    settingsStore.updateConfig({
      behavior: { ...$settingsStore.behavior, [key]: value },
    });
  }
  onMount(() => {
    let disposed = false;
    const stops: (() => void)[] = [];
    void (async () => {
      const stopPane = await listen<string>("settings-pane", ({ payload }) =>
        select(payload),
      );
      const stopError = await listen<string>(
        "preferences-runtime-error",
        ({ payload }) => {
          runtimeError = payload;
        },
      );
      if (disposed) {
        stopPane();
        stopError();
        return;
      }
      stops.push(stopPane, stopError);
      select(
        (await invoke<string>("settings_pane")) ||
          localStorage.getItem("settings-pane") ||
          "general",
      );
      await settingsStore.init();
      analyticsConfigured = await invoke<boolean>("analytics_configured");
      await refreshHelper();
      await emit("preferences-runtime-status-request");
    })();
    return () => {
      disposed = true;
      stops.forEach((stop) => stop());
    };
  });
</script>

<div class="flex h-screen flex-col bg-background">
  <header
    class="flex shrink-0 justify-center border-b border-border bg-card px-6 py-4"
  >
    <ToggleGroup.Root
      type="single"
      value={pane}
      onValueChange={select}
      variant="outline"
      aria-label={t("Раздел настроек")}
    >
      <ToggleGroup.Item value="general" class="px-5"
        ><Settings2 />{t("Общие")}</ToggleGroup.Item
      >
      <ToggleGroup.Item value="appearance" class="px-5"
        ><Palette />{t("Оформление")}</ToggleGroup.Item
      >
      <ToggleGroup.Item value="privacy" class="px-5"
        ><ShieldCheck />{t("Приватность")}</ToggleGroup.Item
      >
    </ToggleGroup.Root>
  </header>
  <div class="min-h-0 flex-1 overflow-y-auto p-6">
    {#if pane === "general"}
      <h1 class="text-lg font-semibold tracking-tight">{t("Общие")}</h1>
      <p class="mt-1 mb-5 text-sm text-muted-foreground">
        {t("Настройте, как Task Manager следит за системой.")}
      </p>
      <fieldset disabled={!$settingsStatus.ready} class="space-y-5">
        <Card.Root size="sm"
          ><Card.Header><Card.Title>{t("Язык")}</Card.Title></Card.Header
          ><Card.Content>
            <div class="flex items-center justify-between gap-6">
              <div>
                <Label for="language">{t("Язык интерфейса")}</Label>
                <p class="mt-1 text-xs leading-relaxed text-muted-foreground">
                  {t("Окна перезагрузятся на выбранном языке.")}
                </p>
              </div>
              <NativeSelect.Root
                id="language"
                class="w-40"
                value={$settingsStore.behavior.language ?? "system"}
                onchange={(event) =>
                  save("language", event.currentTarget.value)}
              >
                <option value="system">{t("Как в системе")}</option>
                <option value="en">English</option>
                <option value="ru">Русский</option>
                <option value="zh">简体中文</option>
              </NativeSelect.Root>
            </div>
          </Card.Content></Card.Root
        >
        <Card.Root size="sm"
          ><Card.Header><Card.Title>{t("Мониторинг")}</Card.Title></Card.Header
          ><Card.Content>
            <div class="flex items-center justify-between gap-6">
              <div>
                <Label for="refresh-interval">{t("Интервал обновления")}</Label>
                <p class="mt-1 text-xs leading-relaxed text-muted-foreground">
                  {t("Действует для приложения и обзора в строке меню.")}
                </p>
              </div>
              <NativeSelect.Root
                id="refresh-interval"
                class="w-28"
                value={rate}
                onchange={(event) =>
                  save("refreshRate", Number(event.currentTarget.value))}
              >
                {#each options as option}<option value={option.value}
                    >{option.label}</option
                  >{/each}
              </NativeSelect.Root>
            </div>
            <p class="mt-1 text-xs text-muted-foreground">
              {t(
                "Длинный интервал снижает фоновую нагрузку. Паузу и возобновление можно включить на панели приложения.",
              )}
            </p>
          </Card.Content></Card.Root
        >
        <Card.Root size="sm"
          ><Card.Header
            ><Card.Title>{t("Помощник в строке меню")}</Card.Title></Card.Header
          ><Card.Content class="gap-5">
            <div class="flex items-start gap-3">
              <Checkbox
                id="show-menu-icon"
                class="mt-0.5"
                checked={$settingsStore.behavior.menuBarEnabled}
                onCheckedChange={(value) => save("menuBarEnabled", value)}
              />
              <div>
                <Label for="show-menu-icon"
                  >{t("Показывать значок в строке меню")}</Label
                >
                <p class="mt-1 text-xs leading-relaxed text-muted-foreground">
                  {t(
                    "Показания процессора, памяти, графики и сети всегда под рукой.",
                  )}
                </p>
              </div>
            </div>
            <div class="flex items-start gap-3">
              <Checkbox
                id="keep-running"
                class="mt-0.5"
                checked={$settingsStore.behavior.keepRunning}
                disabled={!$settingsStore.behavior.menuBarEnabled}
                onCheckedChange={(value) => save("keepRunning", value)}
              />
              <div
                class={!$settingsStore.behavior.menuBarEnabled
                  ? "opacity-50"
                  : ""}
              >
                <Label for="keep-running"
                  >{t("Продолжать работу после закрытия окна")}</Label
                >
                <p class="mt-1 text-xs leading-relaxed text-muted-foreground">
                  {t(
                    "Работа продолжится в строке меню. Чтобы выйти полностью, выберите «Выйти из Task Manager».",
                  )}
                </p>
              </div>
            </div>
          </Card.Content></Card.Root
        >
        <Card.Root size="sm"
          ><Card.Header
            ><Card.Title>{t("Доступ к системным процессам")}</Card.Title
            ></Card.Header
          ><Card.Content class="gap-3">
            <p class="text-xs leading-relaxed text-muted-foreground">
              {t(
                "Помощник с правами администратора показывает в карточках процессов открытые файлы и сетевые соединения служб других пользователей, например WindowServer. Он только читает: ничего не завершает, не приостанавливает и не меняет, и отвечает только вашей учётной записи. При установке и удалении macOS спросит пароль администратора.",
              )}
            </p>
            <p class="text-sm">
              {#if !helper}{t("Состояние неизвестно.")}
              {:else if helper.running}{t("Установлен и работает.")}
              {:else if helper.outdated}{t(
                  "Установлен от старой версии Task Manager: переустановите.",
                )}
              {:else if helper.installed}{t("Установлен, но не отвечает.")}
              {:else}{t("Не установлен.")}{/if}
            </p>
            <div class="flex gap-2">
              <Button
                size="sm"
                variant="outline"
                disabled={helperBusy}
                onclick={() => changeHelper("install_helper")}
                >{helper?.installed
                  ? t("Переустановить")
                  : t("Установить")}</Button
              >
              {#if helper?.installed}<Button
                  size="sm"
                  variant="outline"
                  disabled={helperBusy}
                  onclick={() => changeHelper("uninstall_helper")}
                  >{t("Удалить")}</Button
                >{/if}
            </div>
            {#if helperError}<p class="text-xs text-destructive">
                {helperError}
              </p>{/if}
          </Card.Content></Card.Root
        >
      </fieldset>
    {:else if pane === "privacy"}
      <h1 class="text-lg font-semibold tracking-tight">{t("Приватность")}</h1>
      <p class="mt-1 mb-5 text-sm text-muted-foreground">
        {t("Данные о вашей системе остаются на вашем компьютере.")}
      </p>
      <div class="space-y-5">
        <Card.Root size="sm"
          ><Card.Header
            ><Card.Title>{t("Простой счётчик запусков")}</Card.Title
            ></Card.Header
          ><Card.Content class="gap-3">
            <p class="text-sm leading-relaxed">
              {t(
                "Официальные сборки отправляют одно событие открытия при каждом запуске вместе с версией приложения. Это работает независимо от необязательной настройки ниже.",
              )}
            </p>
            <p class="text-xs leading-relaxed text-muted-foreground">
              {t(
                "Постоянный идентификатор и показания системы не передаются. Это считает запуски, а не уникальных людей. Ретранслятор получает ваш IP-адрес для обработки запроса, но не пересылает его в Google Analytics и не хранит журналы запросов.",
              )}
            </p>
            {#if !analyticsConfigured}<p class="text-xs text-muted-foreground">
                {t(
                  "В этой сборке аналитика не подключена. События не отправляются.",
                )}
              </p>{/if}
          </Card.Content></Card.Root
        >
        <Card.Root size="sm"
          ><Card.Header
            ><Card.Title>{t("Помочь улучшить Task Manager")}</Card.Title
            ></Card.Header
          ><Card.Content class="gap-4">
            <div class="flex items-start gap-3">
              <Checkbox
                id="usage-analytics"
                class="mt-0.5"
                checked={$settingsStore.behavior.usageAnalytics}
                disabled={!$settingsStatus.ready || !analyticsConfigured}
                onCheckedChange={(value) => save("usageAnalytics", value)}
              />
              <div>
                <Label for="usage-analytics"
                  >{t("Делиться статистикой использования")}</Label
                >
                <p class="mt-1 text-xs leading-relaxed text-muted-foreground">
                  {t(
                    "По умолчанию выключено. Передаётся, какие разделы ресурсов, темы и несколько элементов управления вы используете, а также версия приложения и семейство операционной системы. Используется случайный идентификатор установки, который удаляется при выключении.",
                  )}
                </p>
              </div>
            </div>
            <p class="text-xs leading-relaxed text-muted-foreground">
              {t(
                "Никогда не передаются имена процессов, команды, текст поиска, номера портов, пути к файлам, а также показания процессора, памяти и GPU. Рекламные идентификаторы не используются. Мониторинг работает без подключения к интернету.",
              )}
            </p>
            <Button
              href="https://abdenasser.github.io/neohtop/privacy.html"
              target="_blank"
              rel="noreferrer"
              variant="outline"
              size="sm"
              class="self-start"
              >{t("Прочитать уведомление о приватности")}</Button
            >
          </Card.Content></Card.Root
        >
      </div>
    {:else}
      <h1 class="text-lg font-semibold tracking-tight">{t("Оформление")}</h1>
      <p class="mt-1 mb-5 text-sm text-muted-foreground">
        {t("Все темы Task Manager, во всех окнах.")}
      </p>
      <ThemeGallery embedded />
    {/if}
  </div>
  <footer class="shrink-0 border-t border-border bg-card px-6 py-3">
    {#if $settingsStatus.error || runtimeError}
      <div
        role="alert"
        class="flex items-center justify-between gap-3 text-xs text-destructive"
      >
        <span>{$settingsStatus.error || runtimeError}</span><Button
          variant="outline"
          size="sm"
          onclick={() => {
            void settingsStore.retry();
            void emit("preferences-runtime-retry");
          }}>{t("Повторить")}</Button
        >
      </div>
    {:else}<p role="status" class="text-xs text-muted-foreground">
        {!$settingsStatus.ready
          ? t("Загрузка настроек…")
          : $settingsStatus.saving
            ? t("Сохранение изменений…")
            : t("Изменения сохраняются автоматически.")}
      </p>{/if}
  </footer>
</div>
