/**
 * Navigation helpers (desktop-app/36): the one nav order (`app/nav-lists.ts` derives the sidebar, `g` chord and
 * palette lists from it), plus the remembered sidebar state. Sections and keys come
 * from `ui-contract.ts`; route titles, icons and hotkeys stay in `app/routes.tsx`.
 */
import type { RouteName } from "./router";
import { PREF_KEYS, navRoutes } from "./ui-contract";

/** The slice of `Storage` used here, so tests can pass a fake. */
export type KV = Pick<Storage, "getItem" | "setItem">;

function defaultStore(): KV | null {
  try {
    return globalThis.localStorage ?? null;
  } catch {
    return null;
  }
}

function read(key: string, kv: KV | null): string | null {
  try {
    return kv?.getItem(key) ?? null;
  } catch {
    return null;
  }
}

function write(key: string, value: string, kv: KV | null) {
  try {
    kv?.setItem(key, value);
  } catch {
    /* storage unavailable */
  }
}

/** The sections in order, then Settings. */
export function shellRoutes(): RouteName[] {
  return [...navRoutes(), "settings"];
}

/* ---------------------------------------------------------------- remembered state */

/** Sidebar open state; open unless a previous run closed it. */
export function readSidebarOpen(kv: KV | null = defaultStore()): boolean {
  return read(PREF_KEYS.sidebarOpen, kv) !== "0";
}

export function writeSidebarOpen(open: boolean, kv: KV | null = defaultStore()) {
  write(PREF_KEYS.sidebarOpen, open ? "1" : "0", kv);
}
