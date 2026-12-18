// Plain-language "what is this" for a process in the "what loads it" lists.
// Known macOS services and popular programs come from the table; the rest is
// described from what the command line shows (app bundle, extension, script).
import { t } from "$lib/i18n";

/** Exact process names (lower case).
 * @type {Record<string, string>} */
const KNOWN = {
  kernel_task: t(
    "Ядро macOS. Под нагрузкой часто означает охлаждение: система занимает процессор, чтобы он не перегрелся",
  ),
  launchd: t("Запускает и перезапускает все службы macOS"),
  windowserver: t(
    "Рисует всё, что на экране: окна, анимации, внешние мониторы",
  ),
  mds: t("Spotlight: следит за изменениями файлов для поиска"),
  mds_stores: t("Spotlight: строит поисковый индекс файлов"),
  mdworker: t("Spotlight: читает содержимое файлов для поиска"),
  mdworker_shared: t("Spotlight: читает содержимое файлов для поиска"),
  corespotlightd: t("Spotlight: индексирует данные программ"),
  backupd: t("Time Machine: делает резервную копию"),
  "backupd-helper": t("Time Machine: готовит резервную копию"),
  bird: t("iCloud Drive: синхронизирует файлы с облаком"),
  cloudd: t("iCloud: синхронизирует данные программ с облаком"),
  fileproviderd: t(
    "Синхронизирует облачные папки (iCloud, Dropbox, Google Drive)",
  ),
  nsurlsessiond: t(
    "Фоновые загрузки macOS: обновления, iCloud, App Store, файлы программ",
  ),
  softwareupdated: t("Проверяет и скачивает обновления macOS"),
  appstoreagent: t("App Store: скачивает и обновляет программы"),
  photoanalysisd: t("Фото: распознаёт лица и объекты в медиатеке"),
  mediaanalysisd: t(
    "Анализирует фото и видео (поиск по содержимому, Live Text)",
  ),
  photolibraryd: t("Фото: обслуживает медиатеку"),
  coreaudiod: t("Звук: смешивает и выводит аудио всех программ"),
  trustd: t("Проверяет сертификаты и подписи программ"),
  syspolicyd: t("Gatekeeper: проверяет скачанные программы перед запуском"),
  xprotectservice: t("XProtect: антивирусная проверка macOS"),
  xprotect: t("XProtect: антивирусная проверка macOS"),
  mobileassetd: t("Скачивает голоса, словари и модели Apple"),
  siriknowledged: t("Siri: обновляет базу знаний"),
  "com.apple.webkit.webcontent": t(
    "Вкладка или веб-страница внутри Safari или другой программы",
  ),
  "com.apple.webkit.networking": t(
    "Сетевые запросы веб-страниц Safari и WebKit",
  ),
  "com.apple.webkit.gpu": t(
    "Отрисовка веб-страниц Safari и WebKit на видеокарте",
  ),
  mdnsresponder: t(
    "Определяет адреса сайтов (DNS) и устройства в локальной сети",
  ),
  apsd: t("Принимает push-уведомления Apple"),
  rapportd: t("Связь с вашими устройствами Apple рядом (Handoff, AirDrop)"),
  sharingd: t("AirDrop, Handoff и общий буфер обмена"),
  bluetoothd: t("Bluetooth: клавиатуры, мыши, наушники"),
  airportd: t("Wi-Fi: подключение и поиск сетей"),
  configd: t("Сетевые настройки macOS"),
  powerd: t("Управление питанием и сном"),
  logd: t("Системный журнал macOS"),
  distnoted: t("Рассылает уведомления между программами"),
  cfprefsd: t("Хранит настройки программ"),
  dock: t("Dock, Launchpad и переключение рабочих столов"),
  finder: t("Finder: окна файлов и рабочий стол"),
  systemuiserver: t("Значки в строке меню"),
  controlcenter: t("Пункт управления и значки строки меню"),
  loginwindow: t("Вход в систему и экран блокировки"),
  "screen time agent": t("Экранное время"),
  spotlight: t("Окно поиска Spotlight"),
  safari: t("Браузер Safari"),
  "google chrome": t("Браузер Google Chrome"),
  firefox: t("Браузер Firefox"),
  arc: t("Браузер Arc"),
  telegram: t("Мессенджер Telegram"),
  slack: t("Мессенджер Slack"),
  zoom: t("Видеозвонки Zoom"),
  "zoom.us": t("Видеозвонки Zoom"),
  claude: t("Claude: агент или приложение Claude"),
  "claude helper": t(
    "Claude: вспомогательный процесс приложения (окна, сеть, расширения)",
  ),
  codex: t("Codex: агент OpenAI"),
  node: t("Node.js: JavaScript-программа или сервер разработки"),
  bun: t("Bun: JavaScript-программа или сервер разработки"),
  deno: t("Deno: JavaScript-программа"),
  python: t("Программа на Python"),
  python3: t("Программа на Python"),
  ruby: t("Программа на Ruby"),
  java: t("Программа на Java"),
  cargo: t("Сборка программы на Rust"),
  rustc: t("Компилятор Rust: собирает программу"),
  clang: t("Компилятор C/C++: собирает программу"),
  swift: t("Компилятор Swift"),
  "swift-frontend": t("Компилятор Swift: собирает программу"),
  xcodebuild: t("Xcode: сборка проекта"),
  git: t("Git: работа с репозиторием"),
  curl: t("Скачивает или отправляет данные по сети"),
  wget: t("Скачивает файлы из интернета"),
  rsync: t("Копирует или синхронизирует файлы"),
  ssh: t("Подключение к удалённому серверу"),
  ollama: t("Ollama: локальная языковая модель"),
  omlx: t("oMLX: сервер локальной языковой модели"),
  "lm studio": t("LM Studio: локальная языковая модель"),
  "docker desktop": t("Docker: контейнеры"),
  "com.docker.backend": t("Docker: виртуальная машина с контейнерами"),
  qemu: t("Виртуальная машина"),
  "qemu-system-aarch64": t("Виртуальная машина"),
  "com.apple.virtualization.virtualmachine": t(
    "Виртуальная машина (Apple Virtualization)",
  ),
  ffmpeg: t("Перекодирует видео или звук"),
  "task manager": t("Этот Task Manager"),
};

/** Substring rules on the lower-case name or command, first match wins.
 * @type {Array<[RegExp, string]>} */
const PATTERNS = [
  [/helper \(renderer\)/, t("вкладка или окно браузера")],
  [/helper \(gpu\)/, t("отрисовка браузера на видеокарте")],
  [/helper \(plugin\)/, t("расширение или плагин браузера")],
  [/mlx_lm|mlx-lm|mlx_vlm|mlx-serve/, t("запускает локальную модель на MLX")],
  [
    /huggingface|hf_transfer|snapshot_download|hf-hub|mlx-community\//,
    t("работает с моделями Hugging Face (скачивание или загрузка)"),
  ],
  [
    /llama-server|llama\.cpp|llama-cli/,
    t("запускает локальную модель llama.cpp"),
  ],
  [/pytest|vitest|jest|cargo test|npm test/, t("прогоняет тесты")],
  [/vite|webpack|next dev|npm run dev/, t("сервер разработки сайта")],
  [/tauri/, t("сборка или запуск приложения Tauri")],
];

/**
 * @param {string} command
 * @returns {string | null} outermost app bundle name
 */
function appBundle(command) {
  const match = /\/([^/]+)\.app\//.exec(command);
  return match ? match[1] : null;
}

/**
 * @param {string} command
 * @returns {string | null} script file passed to an interpreter
 */
function scriptFile(command) {
  const args = command.split(/\s+/).slice(1);
  const script = args.find(
    (a) => !a.startsWith("-") && /\.(py|sh|js|mjs|ts|rb|pl)$/.test(a),
  );
  return script ? (script.split("/").pop() ?? null) : null;
}

/**
 * @param {{ name: string, command?: string, owner?: string, owner_kind?: string }} p
 * @returns {string}
 */
export function describeProcess(p) {
  const name = (p.name ?? "").trim();
  const lower = name.toLowerCase();
  const command = p.command ?? "";
  const lowerCommand = command.toLowerCase();
  const app = appBundle(command);
  const parts = [];

  // App extensions run on behalf of an app: VPNs relay everyone's traffic.
  const extension = /\/([^/]+)\.appex\//.exec(command)?.[1];
  if (extension && app) {
    parts.push(
      /tunnel|vpn|packet|proxy/i.test(extension)
        ? t(
            "VPN {app}: пропускает через себя трафик других программ, поэтому сам почти ничего не качает",
            { app },
          )
        : t("Расширение программы {app}", { app }),
    );
  } else if (KNOWN[lower]) {
    parts.push(KNOWN[lower]);
  } else {
    const helper = /^(.*?) helper\b/i.exec(name)?.[1];
    if (helper && KNOWN[helper.toLowerCase()])
      parts.push(
        t("{description}: вспомогательный процесс", {
          description: KNOWN[helper.toLowerCase()],
        }),
      );
    else if (app && app.toLowerCase() !== lower && KNOWN[app.toLowerCase()])
      parts.push(
        t("{description}: вспомогательный процесс", {
          description: KNOWN[app.toLowerCase()],
        }),
      );
    else if (app) parts.push(t("Программа {app}", { app }));
    else if (/^python/i.test(name)) parts.push(t("Программа на Python"));
  }

  const script = scriptFile(command);
  if (script) parts.push(t("скрипт {script}", { script }));
  const pattern = PATTERNS.find(
    ([re]) => re.test(lowerCommand) || re.test(lower),
  );
  if (pattern) parts.push(pattern[1]);

  if (!parts.length) {
    if (command.startsWith("/System/") || command.startsWith("/usr/libexec/"))
      parts.push(t("Служба macOS"));
    else if (p.owner_kind === "system") parts.push(t("Системный процесс"));
    else parts.push(t("Программа без описания"));
  }
  const [first, ...rest] = parts;
  return [first, ...rest].join(", ");
}

/** Who started it, when that adds something to the description. */
export function ownerLine(
  /** @type {{ name: string, command?: string, owner?: string, owner_kind?: string }} */ p,
) {
  if (!p.owner) return "";
  // Another user's process (a macOS daemon) hides its command line, which
  // makes it look like a detached script: say nothing rather than mislabel it.
  if (p.owner_kind === "script" && !p.command)
    return t("Служба другого пользователя");
  if (p.owner_kind === "system") return t("Часть macOS");
  if (p.owner_kind === "agent")
    return t("Запущено сессией {owner}", { owner: p.owner });
  if (p.owner_kind === "script")
    return t("Запущено отдельно: {owner}", { owner: p.owner });
  if (p.owner.toLowerCase() === p.name.toLowerCase()) return "";
  return t("Входит в {owner}", { owner: p.owner });
}
