/** Open/close state for the global Quick Add dialog, callable from anywhere. */
import { useSyncExternalStore } from "react";
import type { Priority } from "@/lib/types";
import { setUnsaved } from "@/lib/unsaved";

export interface QuickAddDefaults {
  /** Project id. */
  project?: string;
  section?: string;
  /** Floating due string. */
  due?: string;
  labels?: string[];
  priority?: Priority;
  owner?: string;
  /** Parent task id (adds a subtask). */
  parent?: string;
  /** Prefill the input text. */
  text?: string;
}

interface State {
  open: boolean;
  defaults: QuickAddDefaults | null;
  /** Bumped on every open so the dialog can reset. */
  nonce: number;
}

let state: State = { open: false, defaults: null, nonce: 0 };
const listeners = new Set<() => void>();
const set = (s: State) => {
  state = s;
  listeners.forEach((l) => l());
};

/** Open Quick Add. Without defaults it infers context from the current route. */
export function openQuickAdd(defaults?: QuickAddDefaults) {
  set({ open: true, defaults: defaults ?? null, nonce: state.nonce + 1 });
}

export function closeQuickAdd() {
  set({ ...state, open: false });
}

export function useQuickAddState(): State {
  return useSyncExternalStore(
    (cb) => {
      listeners.add(cb);
      return () => listeners.delete(cb);
    },
    () => state,
  );
}

/** Values picked in the Quick Add UI. They win over the typed text and the context. */
export interface Overrides {
  due?: string | null;
  priority?: Priority | null;
  project?: string | null;
}

/** What was typed and picked in Quick Add and not yet added. Kept in memory for the next open. */
export interface QuickAddDraft {
  text: string;
  desc: string;
  over: Overrides;
  /** Context labels the operator removed. */
  dropped: string[];
}

const NO_DRAFT: QuickAddDraft = { text: "", desc: "", over: {}, dropped: [] };
let draft = NO_DRAFT;

export function quickAddDraft(): QuickAddDraft {
  return draft;
}

/** Picks belong to typed text: without any, nothing is kept. */
export function saveQuickAddDraft(next: QuickAddDraft) {
  const typed = !!(next.text.trim() || next.desc.trim());
  draft = typed ? next : NO_DRAFT;
  setUnsaved("quick-add", typed);
}

/** With `added`, clears only if the draft is still what was added (not newer typing). */
export function clearQuickAddDraft(added?: Pick<QuickAddDraft, "text" | "desc">) {
  if (!added || (added.text === draft.text && added.desc === draft.desc)) saveQuickAddDraft(NO_DRAFT);
}
