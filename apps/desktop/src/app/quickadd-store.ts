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
/** Submitted and not yet answered: no other box is given these. */
const sending = new Set<{ sent: QuickAddDraft }>();
/** Failed saves that newer typing kept out of the draft. */
let failed: QuickAddDraft[] = [];
/** The open box, offered the content of a failed save. It answers whether it took it. */
let takeBack: ((sent: QuickAddDraft) => boolean) | null = null;

const typed = (d: QuickAddDraft) => !!(d.text.trim() || d.desc.trim());
const same = (a: Pick<QuickAddDraft, "text" | "desc">, b: Pick<QuickAddDraft, "text" | "desc">) => a.text === b.text && a.desc === b.desc;
const flag = () => setUnsaved("quick-add", typed(draft) || sending.size > 0 || failed.length > 0);

/** What a newly opened box starts with. */
export function quickAddDraft(): QuickAddDraft {
  const free = typed(draft) && ![...sending].some((s) => same(s.sent, draft));
  if (free) return draft;
  const next = failed.shift();
  if (!next) return NO_DRAFT;
  draft = next;
  return next;
}

/** Picks belong to typed text: without any, nothing is kept. */
export function saveQuickAddDraft(next: QuickAddDraft) {
  draft = typed(next) ? next : NO_DRAFT;
  flag();
}

/** With `added`, clears only if the draft is still what was added (not newer typing). */
export function clearQuickAddDraft(added?: Pick<QuickAddDraft, "text" | "desc">) {
  if (!added || same(added, draft)) saveQuickAddDraft(NO_DRAFT);
}

/** Marks `sent` as on its way; report the outcome on the result. */
export function sendQuickAddDraft(sent: QuickAddDraft) {
  const entry = { sent };
  sending.add(entry);
  flag();
  return {
    added() {
      sending.delete(entry);
      clearQuickAddDraft(entry.sent);
      flag();
    },
    /** `shown`: the box that sent it is still open and still holds it. */
    failed(shown: boolean) {
      sending.delete(entry);
      if (!shown && !same(entry.sent, draft) && !takeBack?.(entry.sent)) {
        if (typed(draft)) failed.push(entry.sent);
        else draft = entry.sent;
      }
      flag();
    },
  };
}

export function onQuickAddSendFailed(take: (sent: QuickAddDraft) => boolean) {
  takeBack = take;
  return () => {
    if (takeBack === take) takeBack = null;
  };
}

/** After a vault change: project ids and context labels belong to the old vault. */
export function forgetQuickAddVault() {
  const strip = (d: QuickAddDraft): QuickAddDraft => {
    const over = { ...d.over };
    delete over.project;
    return { ...d, over, dropped: [] };
  };
  draft = strip(draft);
  failed = failed.map(strip);
  for (const entry of sending) entry.sent = strip(entry.sent);
}
