/** Which typed text would be lost if the app closed now. */
import { useEffect, useId } from "react";

const dirtyKeys = new Set<string>();
const listeners = new Set<() => void>();

const change = (mutate: () => void) => {
  const before = hasUnsaved();
  mutate();
  if (before !== hasUnsaved()) for (const listener of [...listeners]) listener();
};

export function setUnsaved(key: string, dirty: boolean): void {
  change(() => {
    if (dirty) dirtyKeys.add(key);
    else dirtyKeys.delete(key);
  });
}

export function hasUnsaved(): boolean {
  return dirtyKeys.size > 0;
}

/** Fires only when `hasUnsaved()` flips. */
export function subscribeUnsaved(listener: () => void): () => void {
  listeners.add(listener);
  return () => void listeners.delete(listener);
}

/** `retained`: the draft outlives the component (per-target draft store), so the flag stays on
 *  unmount. Otherwise the key is made unique per mount and cleared on unmount. */
export function useUnsaved(key: string, dirty: boolean, opts?: { retained?: boolean }): void {
  const id = useId();
  const retained = !!opts?.retained;
  const own = retained ? key : `${key}${id}`;
  useEffect(() => {
    setUnsaved(own, dirty);
    if (!retained) return () => setUnsaved(own, false);
  }, [own, dirty, retained]);
}

/** Calls `send(hasUnsaved())` at once and on every flip; returns unsubscribe. */
export function startUnsavedSync(send: (dirty: boolean) => unknown): () => void {
  send(hasUnsaved());
  return subscribeUnsaved(() => void send(hasUnsaved()));
}

/** Clears every flag whose key starts with `prefix` (the item is gone, its draft unreachable). */
export function clearUnsaved(prefix: string): void {
  change(() => {
    for (const key of dirtyKeys) if (key.startsWith(prefix)) dirtyKeys.delete(key);
  });
}

/** Tests only. */
export function resetUnsaved(): void {
  dirtyKeys.clear();
  listeners.clear();
}
