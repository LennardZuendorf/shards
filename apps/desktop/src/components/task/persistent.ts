/**
 * Per-viewer UI preferences in localStorage (never vault data). Its own module so the task-view
 * engine can depend on it without pulling in the data hooks of `hooks.ts`, which re-exports both.
 */
import { useCallback, useMemo, useState } from "react";

export function readStored<T>(key: string, fallback: T): T {
  try {
    const raw = window.localStorage.getItem(key);
    return raw === null ? fallback : (JSON.parse(raw) as T);
  } catch {
    return fallback;
  }
}

/** Per-viewer UI preference in localStorage (never vault data). Survives blocked storage. */
export function usePersistentState<T>(key: string, fallback: T): [T, (v: T | ((prev: T) => T)) => void] {
  const [state, setState] = useState<{ key: string; value: T }>(() => ({ key, value: readStored(key, fallback) }));
  // Key changed (e.g. another project): re-read synchronously.
  const current = state.key === key ? state.value : readStored(key, fallback);
  if (state.key !== key) setState({ key, value: current });
  const set = useCallback(
    (v: T | ((prev: T) => T)) => {
      setState((s) => {
        const prev = s.key === key ? s.value : readStored(key, fallback);
        const next = typeof v === "function" ? (v as (p: T) => T)(prev) : v;
        try {
          window.localStorage.setItem(key, JSON.stringify(next));
        } catch {
          /* storage unavailable: keep in memory */
        }
        return { key, value: next };
      });
    },
    // fallback is a literal at call sites; key drives identity.
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [key],
  );
  return [current, set];
}

/** A Set-valued persistent toggle (collapsed groups / parents). */
export function usePersistentSet(key: string): [ReadonlySet<string>, (id: string) => void] {
  const [list, setList] = usePersistentState<string[]>(key, []);
  const set = useMemo(() => new Set(list), [list]);
  const toggle = useCallback((id: string) => setList((l) => (l.includes(id) ? l.filter((x) => x !== id) : [...l, id])), [setList]);
  return [set, toggle];
}
