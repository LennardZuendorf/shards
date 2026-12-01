/**
 * The one device-local storage adapter for view state. A value the browser refuses is kept in
 * memory for the session, and every reader (a list's hooks, the saved-views store) goes through
 * the same adapter, so a blocked localStorage never makes them disagree.
 */

/** The slice of `Storage` the adapter uses, so tests can pass a fake. */
export type ViewsKV = Pick<Storage, "getItem" | "setItem" | "removeItem">;

export interface ViewStorage {
  read(key: string): string | null;
  write(key: string, value: string): void;
  remove(key: string): void;
}

function defaultKV(): ViewsKV | null {
  try {
    return (typeof window !== "undefined" ? window.localStorage : globalThis.localStorage) ?? null;
  } catch {
    return null;
  }
}

export function createViewStorage(getKV: () => ViewsKV | null = defaultKV): ViewStorage {
  const memory = new Map<string, string>();
  return {
    read(key) {
      if (memory.has(key)) return memory.get(key) ?? null;
      try {
        return getKV()?.getItem(key) ?? null;
      } catch {
        return null;
      }
    },
    write(key, value) {
      try {
        const kv = getKV();
        if (!kv) throw new Error("no storage");
        kv.setItem(key, value);
        memory.delete(key);
      } catch {
        memory.set(key, value);
      }
    },
    remove(key) {
      memory.delete(key);
      try {
        getKV()?.removeItem(key);
      } catch {
        /* storage unavailable */
      }
    },
  };
}

/** The adapter the app's lists and the saved-views store share. */
export const viewStorage: ViewStorage = createViewStorage();
