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
  { value: 2000, label: "2 с" },
  { value: 3000, label: "3 с" },
  { value: 5000, label: "5 с" },
  { value: 10000, label: "10 с" },
  { value: 30000, label: "30 с" },
];

export const STATUS_OPTIONS = [
  { value: "all", label: "Все статусы" },
  { value: "running", label: "Выполняется" },
  { value: "sleeping", label: "Спит" },
  { value: "idle", label: "Простаивает" },
  { value: "unknown", label: "Неизвестно" },
];

export const THEME_GROUPS = [
  {
    label: "Тёмные",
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
    label: "Светлые",
    themes: ["githubLight", "solarizedLight", "oneLight", "ayuLight"],
  },
  {
    label: "Тёплые",
    themes: ["gruvbox"],
  },
  {
    label: "Холодные",
    themes: ["nord", "oneDark"],
  },
  {
    label: "Весёлые",
    themes: ["bubblegum", "rosePine", "cottonCandy", "synthwave", "candyfloss"],
  },
  {
    label: "Ретро",
    themes: ["terminal", "amber", "ibmPC"],
  },
  {
    label: "Доступность",
    themes: ["highContrast"],
  },
];
