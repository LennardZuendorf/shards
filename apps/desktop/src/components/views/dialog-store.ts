/**
 * Open/close state for the saved-views dialogs (New view, Manage views), callable from the
 * sidebar, the palette and the page header. Mirrors `app/project-dialog-store`; `SavedViewsHost`
 * renders them and `nonce` mounts each one fresh so a cancelled draft never comes back.
 */
import { useSyncExternalStore } from "react";

export type SavedViewsDialogState = { kind: "none"; nonce: number } | { kind: "new"; fromCurrent: boolean; nonce: number } | { kind: "manage"; nonce: number };

let state: SavedViewsDialogState = { kind: "none", nonce: 0 };
const listeners = new Set<() => void>();
const set = (s: SavedViewsDialogState) => {
  state = s;
  listeners.forEach((l) => l());
};

/** `fromCurrent` starts the dialog from the list on screen (its scope, grouping and sort). */
export function openNewView(opts: { fromCurrent?: boolean } = {}) {
  set({ kind: "new", fromCurrent: !!opts.fromCurrent, nonce: state.nonce + 1 });
}

export function openManageViews() {
  set({ kind: "manage", nonce: state.nonce + 1 });
}

export function closeSavedViewsDialog() {
  set({ kind: "none", nonce: state.nonce });
}

export function useSavedViewsDialog(): SavedViewsDialogState {
  return useSyncExternalStore(
    (cb) => {
      listeners.add(cb);
      return () => listeners.delete(cb);
    },
    () => state,
    () => state,
  );
}
