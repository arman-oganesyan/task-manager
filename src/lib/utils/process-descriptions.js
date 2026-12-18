// Plain-language "what is this" for a process in the "what loads it" lists.
// Known macOS services and popular programs come from the table; the rest is
// described from what the command line shows (app bundle, extension, script).

/** Exact process names (lower case).
 * @type {Record<string, string>} */
const KNOWN = {
  kernel_task:
    "Ядро macOS. Под нагрузкой часто означает охлаждение: система занимает процессор, чтобы он не перегрелся",
  launchd: "Запускает и перезапускает все службы macOS",
  windowserver: "Рисует всё, что на экране: окна, анимации, внешние мониторы",
  mds: "Spotlight: следит за изменениями файлов для поиска",
  mds_stores: "Spotlight: строит поисковый индекс файлов",
  mdworker: "Spotlight: читает содержимое файлов для поиска",
  mdworker_shared: "Spotlight: читает содержимое файлов для поиска",
  corespotlightd: "Spotlight: индексирует данные программ",
  backupd: "Time Machine: делает резервную копию",
  "backupd-helper": "Time Machine: готовит резервную копию",
  bird: "iCloud Drive: синхронизирует файлы с облаком",
  cloudd: "iCloud: синхронизирует данные программ с облаком",
  fileproviderd:
    "Синхронизирует облачные папки (iCloud, Dropbox, Google Drive)",
  nsurlsessiond:
    "Фоновые загрузки macOS: обновления, iCloud, App Store, файлы программ",
  softwareupdated: "Проверяет и скачивает обновления macOS",
  appstoreagent: "App Store: скачивает и обновляет программы",
  photoanalysisd: "Фото: распознаёт лица и объекты в медиатеке",
  mediaanalysisd: "Анализирует фото и видео (поиск по содержимому, Live Text)",
  photolibraryd: "Фото: обслуживает медиатеку",
  coreaudiod: "Звук: смешивает и выводит аудио всех программ",
  trustd: "Проверяет сертификаты и подписи программ",
  syspolicyd: "Gatekeeper: проверяет скачанные программы перед запуском",
  xprotectservice: "XProtect: антивирусная проверка macOS",
  xprotect: "XProtect: антивирусная проверка macOS",
  mobileassetd: "Скачивает голоса, словари и модели Apple",
  siriknowledged: "Siri: обновляет базу знаний",
  "com.apple.webkit.webcontent":
    "Вкладка или веб-страница внутри Safari или другой программы",
  "com.apple.webkit.networking": "Сетевые запросы веб-страниц Safari и WebKit",
  "com.apple.webkit.gpu": "Отрисовка веб-страниц Safari и WebKit на видеокарте",
  mdnsresponder: "Определяет адреса сайтов (DNS) и устройства в локальной сети",
  apsd: "Принимает push-уведомления Apple",
  rapportd: "Связь с вашими устройствами Apple рядом (Handoff, AirDrop)",
  sharingd: "AirDrop, Handoff и общий буфер обмена",
  bluetoothd: "Bluetooth: клавиатуры, мыши, наушники",
  airportd: "Wi-Fi: подключение и поиск сетей",
  configd: "Сетевые настройки macOS",
  powerd: "Управление питанием и сном",
  logd: "Системный журнал macOS",
  distnoted: "Рассылает уведомления между программами",
  cfprefsd: "Хранит настройки программ",
  dock: "Dock, Launchpad и переключение рабочих столов",
  finder: "Finder: окна файлов и рабочий стол",
  systemuiserver: "Значки в строке меню",
  controlcenter: "Пункт управления и значки строки меню",
  loginwindow: "Вход в систему и экран блокировки",
  "screen time agent": "Экранное время",
  spotlight: "Окно поиска Spotlight",
  safari: "Браузер Safari",
  "google chrome": "Браузер Google Chrome",
  firefox: "Браузер Firefox",
  arc: "Браузер Arc",
  telegram: "Мессенджер Telegram",
  slack: "Мессенджер Slack",
  zoom: "Видеозвонки Zoom",
  "zoom.us": "Видеозвонки Zoom",
  claude: "Claude: агент или приложение Claude",
  "claude helper":
    "Claude: вспомогательный процесс приложения (окна, сеть, расширения)",
  codex: "Codex: агент OpenAI",
  node: "Node.js: JavaScript-программа или сервер разработки",
  bun: "Bun: JavaScript-программа или сервер разработки",
  deno: "Deno: JavaScript-программа",
  python: "Программа на Python",
  python3: "Программа на Python",
  ruby: "Программа на Ruby",
  java: "Программа на Java",
  cargo: "Сборка программы на Rust",
  rustc: "Компилятор Rust: собирает программу",
  clang: "Компилятор C/C++: собирает программу",
  swift: "Компилятор Swift",
  "swift-frontend": "Компилятор Swift: собирает программу",
  xcodebuild: "Xcode: сборка проекта",
  git: "Git: работа с репозиторием",
  curl: "Скачивает или отправляет данные по сети",
  wget: "Скачивает файлы из интернета",
  rsync: "Копирует или синхронизирует файлы",
  ssh: "Подключение к удалённому серверу",
  ollama: "Ollama: локальная языковая модель",
  omlx: "oMLX: сервер локальной языковой модели",
  "lm studio": "LM Studio: локальная языковая модель",
  "docker desktop": "Docker: контейнеры",
  "com.docker.backend": "Docker: виртуальная машина с контейнерами",
  qemu: "Виртуальная машина",
  "qemu-system-aarch64": "Виртуальная машина",
  "com.apple.virtualization.virtualmachine":
    "Виртуальная машина (Apple Virtualization)",
  ffmpeg: "Перекодирует видео или звук",
  "task manager": "Этот Task Manager",
};

/** Substring rules on the lower-case name or command, first match wins.
 * @type {Array<[RegExp, string]>} */
const PATTERNS = [
  [/helper \(renderer\)/, "вкладка или окно браузера"],
  [/helper \(gpu\)/, "отрисовка браузера на видеокарте"],
  [/helper \(plugin\)/, "расширение или плагин браузера"],
  [/mlx_lm|mlx-lm|mlx_vlm|mlx-serve/, "запускает локальную модель на MLX"],
  [
    /huggingface|hf_transfer|snapshot_download|hf-hub|mlx-community\//,
    "работает с моделями Hugging Face (скачивание или загрузка)",
  ],
  [/llama-server|llama\.cpp|llama-cli/, "запускает локальную модель llama.cpp"],
  [/pytest|vitest|jest|cargo test|npm test/, "прогоняет тесты"],
  [/vite|webpack|next dev|npm run dev/, "сервер разработки сайта"],
  [/tauri/, "сборка или запуск приложения Tauri"],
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
        ? `VPN ${app}: пропускает через себя трафик других программ, поэтому сам почти ничего не качает`
        : `Расширение программы ${app}`,
    );
  } else if (KNOWN[lower]) {
    parts.push(KNOWN[lower]);
  } else {
    const helper = /^(.*?) helper\b/i.exec(name)?.[1];
    if (helper && KNOWN[helper.toLowerCase()])
      parts.push(`${KNOWN[helper.toLowerCase()]}: вспомогательный процесс`);
    else if (app && app.toLowerCase() !== lower && KNOWN[app.toLowerCase()])
      parts.push(`${KNOWN[app.toLowerCase()]}: вспомогательный процесс`);
    else if (app) parts.push(`Программа ${app}`);
    else if (/^python/i.test(name)) parts.push("Программа на Python");
  }

  const script = scriptFile(command);
  if (script) parts.push(`скрипт ${script}`);
  const pattern = PATTERNS.find(
    ([re]) => re.test(lowerCommand) || re.test(lower),
  );
  if (pattern) parts.push(pattern[1]);

  if (!parts.length) {
    if (command.startsWith("/System/") || command.startsWith("/usr/libexec/"))
      parts.push("Служба macOS");
    else if (p.owner_kind === "system") parts.push("Системный процесс");
    else parts.push("Программа без описания");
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
    return "Служба другого пользователя";
  if (p.owner_kind === "system") return "Часть macOS";
  if (p.owner_kind === "agent") return `Запущено сессией ${p.owner}`;
  if (p.owner_kind === "script") return `Запущено отдельно: ${p.owner}`;
  if (p.owner.toLowerCase() === p.name.toLowerCase()) return "";
  return `Входит в ${p.owner}`;
}
