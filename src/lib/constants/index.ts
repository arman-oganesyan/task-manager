import { t } from "$lib/i18n";

export const ASCII_ART = `
████████╗ █████╗ ███████╗██╗  ██╗
╚══██╔══╝██╔══██╗██╔════╝██║ ██╔╝
   ██║   ███████║███████╗█████╔╝
   ██║   ██╔══██║╚════██║██╔═██╗
   ██║   ██║  ██║███████║██║  ██╗
   ╚═╝   ╚═╝  ╚═╝╚══════╝╚═╝  ╚═╝
███╗   ███╗ █████╗ ███╗   ██╗ █████╗  ██████╗ ███████╗██████╗
████╗ ████║██╔══██╗████╗  ██║██╔══██╗██╔════╝ ██╔════╝██╔══██╗
██╔████╔██║███████║██╔██╗ ██║███████║██║  ███╗█████╗  ██████╔╝
██║╚██╔╝██║██╔══██║██║╚██╗██║██╔══██║██║   ██║██╔══╝  ██╔══██╗
██║ ╚═╝ ██║██║  ██║██║ ╚████║██║  ██║╚██████╔╝███████╗██║  ██║
╚═╝     ╚═╝╚═╝  ╚═╝╚═╝  ╚═══╝╚═╝  ╚═╝ ╚═════╝ ╚══════╝╚═╝  ╚═╝
`;

export const APP_INFO = {
  name: "Task Manager",
  developer: "Abdenasser",
  github: "https://github.com/Abdenasser/neohtop",
  stack: ["Tauri", "Rust", "Svelte", "TypeScript"],
};

export const ITEMS_PER_PAGE_OPTIONS = [15, 25, 50, 100, 250, 500];

export const REFRESH_RATE_OPTIONS = [
  { value: 2000, label: t("{n} с", { n: 2 }) },
  { value: 3000, label: t("{n} с", { n: 3 }) },
  { value: 5000, label: t("{n} с", { n: 5 }) },
  { value: 10000, label: t("{n} с", { n: 10 }) },
  { value: 30000, label: t("{n} с", { n: 30 }) },
];

export const STATUS_OPTIONS = [
  { value: "all", label: t("Все статусы") },
  { value: "running", label: t("Выполняется") },
  { value: "sleeping", label: t("Спит") },
  { value: "idle", label: t("Простаивает") },
  { value: "unknown", label: t("Неизвестно") },
];

export const THEME_GROUPS = [
  {
    label: t("Тёмные"),
    themes: [
      "catppuccin",
      "dracula",
      "monokaiPro",
      "tokyoNight",
      "solarizedDark",
      "ayuDark",
      "ayuMirage",
    ],
  },
  {
    label: t("Светлые"),
    themes: ["githubLight", "solarizedLight", "oneLight", "ayuLight"],
  },
  {
    label: t("Тёплые"),
    themes: ["gruvbox"],
  },
  {
    label: t("Холодные"),
    themes: ["nord", "oneDark"],
  },
  {
    label: t("Весёлые"),
    themes: ["bubblegum", "rosePine", "cottonCandy", "synthwave", "candyfloss"],
  },
  {
    label: t("Ретро"),
    themes: ["terminal", "amber", "ibmPC"],
  },
  {
    label: t("Доступность"),
    themes: ["highContrast"],
  },
];
