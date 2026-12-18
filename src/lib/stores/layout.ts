import { writable } from "svelte/store";

/** Which main-window blocks are expanded. Kept per machine in localStorage. */
export interface LayoutState {
  resources: boolean;
  groups: boolean;
  processes: boolean;
}

const KEY = "neohtop.layout.v1";
const DEFAULTS: LayoutState = {
  resources: true,
  groups: true,
  processes: true,
};

function load(): LayoutState {
  if (typeof localStorage === "undefined") return DEFAULTS;
  try {
    return { ...DEFAULTS, ...JSON.parse(localStorage.getItem(KEY) ?? "{}") };
  } catch {
    return DEFAULTS;
  }
}

function createLayoutStore() {
  const store = writable<LayoutState>(load());
  store.subscribe((state) => {
    if (typeof localStorage !== "undefined")
      localStorage.setItem(KEY, JSON.stringify(state));
  });
  return {
    subscribe: store.subscribe,
    toggle: (block: keyof LayoutState) =>
      store.update((state) => ({ ...state, [block]: !state[block] })),
    show: (block: keyof LayoutState) =>
      store.update((state) => ({ ...state, [block]: true })),
  };
}

export const layoutStore = createLayoutStore();

/** A resource panel ("cpu", "memory", "gpu"…) asked to open its details,
 *  e.g. from the menu bar overview; the panel clears it once opened. */
export const resourceDetailsRequest = writable<string | null>(null);
