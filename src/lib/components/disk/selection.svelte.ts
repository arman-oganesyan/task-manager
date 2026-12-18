import { SvelteMap } from "svelte/reactivity";

export interface Picked {
  path: string;
  size: number;
  label: string;
  /** App bundles go to the Trash only: Finder can restore them whole. */
  app?: boolean;
}

/** What the user ticked across all tabs; one action bar acts on all of it. */
export class Selection {
  items = new SvelteMap<string, Picked>();

  get count() {
    return this.items.size;
  }
  get size() {
    let total = 0;
    for (const item of this.items.values()) total += item.size;
    return total;
  }
  get hasApps() {
    for (const item of this.items.values()) if (item.app) return true;
    return false;
  }
  has(path: string) {
    return this.items.has(path);
  }
  set(item: Picked, on: boolean) {
    if (on) this.items.set(item.path, item);
    else this.items.delete(item.path);
  }
  toggle(item: Picked) {
    this.set(item, !this.items.has(item.path));
  }
  clear() {
    this.items.clear();
  }
  drop(paths: Iterable<string>) {
    for (const path of paths) this.items.delete(path);
  }
}
