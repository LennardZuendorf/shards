/**
 * Saved views (task-table-views ttv/13): the device-local `shards.views` document (`SavedViewsDoc`
 * v1) and the working copies at `shards.view.view:<id>`. The store logic is React-free and wraps
 * every storage access in try/catch; a blocked or full storage keeps the value in memory for the
 * session, so a view still works and nothing throws. `useSavedViews` and `useSavedViewState`
 * read it through `useSyncExternalStore`, so every hook instance and every tab stays in step.
 *
 * Other code that writes a working key directly (it is plain localStorage) should call
 * `announceViewStateChange()` so the sidebar's modified dot refreshes without a reload.
 */
import { useCallback, useMemo, useSyncExternalStore } from "react";
import { compileQuery, filtersToQuery, parseQuery, printQuery, type QueryContext, type QueryError, type QueryNode } from "./task-query";
import type { Task } from "./types";
import { viewStateKey, type ViewId, type ViewOptions } from "./ui-contract";
import {
  COLUMN_IDS,
  DEFAULT_VIEW_NAME,
  DEFAULT_VIEW_STATE,
  SAVED_VIEWS_KEY,
  isDirty,
  newSavedViewId,
  parseSavedViews,
  parseViewState,
  savedViewId,
  serializeViewState,
  type SavedView,
  type GroupLevel,
  type SavedViewsDoc,
  type SortKey,
  type ViewStateV2,
} from "./view-state";

/* ----------------------------------------------------------------- types */

/** The slice of `Storage` the store uses, so tests can pass a fake. */
export type ViewsKV = Pick<Storage, "getItem" | "setItem" | "removeItem">;

export const MAX_SAVED_VIEWS = 100;
export const MAX_VIEW_NAME = 80;
export const MAX_IMPORT_CHARS = 1_000_000;
/** Dispatched on `window` by writers outside the store; the `storage` event covers other tabs. */
export const VIEW_STATE_EVENT = "shards:view-state";

export type ImportPolicy = "merge" | "replace";

export interface ImportResult {
  ok: boolean;
  /** Views now in the document that came from the file. */
  added: number;
  /** Entries in the file that could not be used. */
  skipped: number;
  /** Imported views whose id was already taken (or unusable) and got a fresh one. */
  renamedIds: number;
  errors: string[];
}

export interface SavedViewsSnapshot {
  doc: SavedViewsDoc;
  /** Views in sidebar order. */
  views: readonly SavedView[];
  byId: ReadonlyMap<string, SavedView>;
  /** Ids whose working copy differs from the saved snapshot. */
  modified: ReadonlySet<string>;
}

/** The parts of a list's state a new saved view keeps; the query is always kept. */
export type SavedViewPart = "layout" | "grouping" | "sorting" | "columns" | "density";
export const SAVED_VIEW_PARTS: readonly SavedViewPart[] = ["layout", "grouping", "sorting", "columns", "density"];

/* ------------------------------------------------------- summaries */

const LAYOUT_LABEL: Record<ViewStateV2["layout"], string> = { list: "List", table: "Table", board: "Board" };
const GROUP_LABEL: Record<GroupLevel, string> = {
  default: "Default",
  none: "None",
  due: "Due date",
  priority: "Priority",
  project: "Project",
  section: "Section",
  assignee: "Assignee",
  label: "Label",
  status: "Status",
};
const SORT_LABEL: Record<SortKey, string> = {
  due: "Due",
  deadline: "Deadline",
  priority: "Priority",
  title: "Title",
  owner: "Owner",
  heldBy: "Held by",
  section: "Section",
  created: "Created",
  updated: "Updated",
};
export const PART_LABEL: Record<SavedViewPart, string> = { layout: "Layout", grouping: "Grouping", sorting: "Sort", columns: "Columns", density: "Density" };

/** One line per stored part, in words. */
export function summarizeViewState(state: ViewStateV2): Record<SavedViewPart, string> {
  const shown = COLUMN_IDS.filter((id) => id !== "select" && state.columns.visibility[id]).length;
  return {
    layout: LAYOUT_LABEL[state.layout],
    grouping: state.grouping.map((g) => GROUP_LABEL[g]).join(" › "),
    sorting: state.sorting.length ? state.sorting.map((s, i) => `${i + 1} ${SORT_LABEL[s.by]} ${s.dir === "asc" ? "↑" : "↓"}`).join(" · ") : "Manual order",
    columns: `${shown} columns shown`,
    density: state.density === "compact" ? "Compact" : "Comfortable",
  };
}

export interface ScopeContext {
  /** A project's display title; unknown ids are used as written (a query matches ids too). */
  projectTitle?: (id: string) => string | undefined;
}

/* ----------------------------------------------------------- name + query */

export function cleanViewName(name: string): string {
  return name.trim().replace(/\s+/g, " ").slice(0, MAX_VIEW_NAME);
}

const isObj = (v: unknown): v is Record<string, unknown> => typeof v === "object" && v !== null && !Array.isArray(v);

const flatten = (n: QueryNode): QueryNode[] => (n.kind === "and" ? n.args.flatMap(flatten) : n.kind === "all" ? [] : [n]);

/**
 * Joins filter texts with `&`, keeping every part. Texts that parse are combined as one canonical
 * query (an `|` part gets its parentheses); a part that does not parse is kept verbatim in
 * parentheses so no text is ever dropped.
 */
export function mergeQueries(...parts: readonly string[]): string {
  const texts = parts.map((p) => p.trim()).filter(Boolean);
  if (texts.length === 0) return "";
  const parsed = texts.map((t) => parseQuery(t));
  if (parsed.every((p) => p.ok)) {
    const args = parsed.flatMap((p) => (p.ok ? flatten(p.ast) : []));
    if (args.length === 0) return "";
    return printQuery(args.length === 1 ? args[0] : { kind: "and", args });
  }
  return texts.length === 1 ? texts[0] : texts.map((t) => `(${t})`).join(" & ");
}

/** The canonical text of one query, or the trimmed text when it does not parse. */
export function canonicalQuery(text: string): string {
  return mergeQueries(text);
}

const term = (t: Extract<QueryNode, { kind: "term" }>["term"]): QueryNode => ({ kind: "term", term: t });

/** Lists that "Save as view" can bake into a query (Waiting on me has no query term). */
export function canSaveAsView(view: ViewId): boolean {
  return view === "inbox" || view === "today" || view === "upcoming" || view.startsWith("project:") || view.startsWith("label:") || view.startsWith("view:");
}

/**
 * The implicit scope of a list as query text: a project list is `#Project`, a label list
 * `@label`, Inbox `#Inbox`, Today `today | overdue` and Upcoming everything dated and not
 * overdue. Saved views and unsupported lists have none (`""`).
 */
export function scopeQueryFor(view: ViewId, ctx: ScopeContext = {}): string {
  let node: QueryNode | null = null;
  if (view === "inbox") node = term({ type: "project", name: "Inbox" });
  else if (view === "today") node = { kind: "or", args: [term({ type: "due", bucket: "overdue" }), term({ type: "due", bucket: "today" })] };
  else if (view === "upcoming") node = { kind: "and", args: [{ kind: "not", arg: term({ type: "due", bucket: "none" }) }, { kind: "not", arg: term({ type: "due", bucket: "overdue" }) }] };
  else if (view.startsWith("project:")) {
    const id = view.slice("project:".length);
    node = term({ type: "project", name: ctx.projectTitle?.(id) ?? id });
  } else if (view.startsWith("label:")) node = term({ type: "label", name: view.slice("label:".length) });
  return node ? printQuery(node) : "";
}

/** `filters` (v1) folded into `query`; a state without them is returned as is. */
export function foldFilters(state: ViewStateV2): ViewStateV2 {
  if (!state.filters) return state;
  const { filters, ...rest } = state;
  return { ...rest, query: mergeQueries(filtersToQuery(filters), state.query) };
}

/** A working state from its stored text; a missing or unreadable value is the saved snapshot. */
export function workingFromRaw(raw: string | null, saved: ViewStateV2, id: string): ViewStateV2 {
  if (raw === null) return saved;
  try {
    return foldFilters(parseViewState(JSON.parse(raw) as unknown, savedViewId(id)));
  } catch {
    return saved;
  }
}

/** The list a route shows, as a `ViewId` (`null` for routes that are not task lists). */
export function viewIdForRoute(name: string, params: Record<string, string | undefined>): ViewId | null {
  switch (name) {
    case "inbox":
    case "today":
    case "upcoming":
    case "waiting":
      return name;
    case "project":
      return params.id ? `project:${params.id}` : null;
    case "label":
      return params.name ? `label:${params.name}` : null;
    case "view":
      return params.id ? `view:${params.id}` : null;
    default:
      return null;
  }
}

export type QueryOutcome = { ok: true; tasks: Task[] } | { ok: false; error: QueryError };

/** The open and claimed tasks a query matches. An invalid query is its error, never an exception. */
export function tasksForQuery(tasks: readonly Task[], query: string, ctx: QueryContext = {}): QueryOutcome {
  const parsed = parseQuery(query);
  if (!parsed.ok) return { ok: false, error: parsed.error };
  const match = compileQuery(parsed.ast, ctx);
  return { ok: true, tasks: tasks.filter((t) => (t.status === "open" || t.status === "claimed") && match(t)) };
}

/** A Display-menu patch applied to a view state (one group level, one sort key, density). */
export function applyOptionsPatch(prev: ViewStateV2, patch: Partial<ViewOptions>): ViewStateV2 {
  const next: ViewStateV2 = { ...prev };
  if (patch.group !== undefined) next.grouping = [patch.group];
  if (patch.density !== undefined) next.density = patch.density;
  if (patch.sort !== undefined || patch.dir !== undefined) {
    const cur = prev.sorting[0];
    const by = patch.sort !== undefined ? (patch.sort === "manual" ? null : patch.sort) : (cur?.by ?? null);
    const dir = patch.dir ?? cur?.dir ?? "asc";
    next.sorting = by === null ? [] : [{ by, dir }, ...(cur?.by === by ? prev.sorting.slice(1) : [])];
  }
  return next;
}

/* -------------------------------------------------------------- the store */

function defaultKV(): ViewsKV | null {
  try {
    return globalThis.localStorage ?? null;
  } catch {
    return null;
  }
}

const EMPTY: SavedViewsSnapshot = { doc: { v: 1, order: [], views: [] }, views: [], byId: new Map(), modified: new Set() };
const emptySnapshot = () => EMPTY;

export function createSavedViewsStore(getKV: () => ViewsKV | null = defaultKV, random: () => number = Math.random) {
  /** Values a blocked storage refused, kept for the session. */
  const memory = new Map<string, string>();
  const listeners = new Set<() => void>();
  let cache: { key: string; snap: SavedViewsSnapshot } | null = null;

  const read = (key: string): string | null => {
    if (memory.has(key)) return memory.get(key) ?? null;
    try {
      return getKV()?.getItem(key) ?? null;
    } catch {
      return null;
    }
  };
  const write = (key: string, value: string) => {
    try {
      const kv = getKV();
      if (!kv) throw new Error("no storage");
      kv.setItem(key, value);
      memory.delete(key);
    } catch {
      memory.set(key, value);
    }
  };
  const remove = (key: string) => {
    memory.delete(key);
    try {
      getKV()?.removeItem(key);
    } catch {
      /* storage unavailable */
    }
  };
  const emit = () => {
    for (const l of [...listeners]) l();
  };

  const readDoc = (): SavedViewsDoc => {
    const raw = read(SAVED_VIEWS_KEY);
    if (raw === null) return { v: 1, order: [], views: [] };
    try {
      return parseSavedViews(JSON.parse(raw) as unknown);
    } catch {
      return { v: 1, order: [], views: [] };
    }
  };
  const writeDoc = (doc: SavedViewsDoc) => {
    write(SAVED_VIEWS_KEY, JSON.stringify(doc));
    emit();
  };
  const ordered = (doc: SavedViewsDoc): SavedView[] => {
    const by = new Map(doc.views.map((v) => [v.id, v]));
    return doc.order.flatMap((id) => (by.has(id) ? [by.get(id) as SavedView] : []));
  };
  /** Doc with `order` listing every view once, in a given preferred order. */
  const withOrder = (doc: SavedViewsDoc, order: readonly string[]): SavedViewsDoc => {
    const ids = new Set(doc.views.map((v) => v.id));
    const next = [...new Set(order.filter((id) => ids.has(id)))];
    for (const v of doc.views) if (!next.includes(v.id)) next.push(v.id);
    return { ...doc, order: next };
  };

  const workingKey = (id: string) => viewStateKey(savedViewId(id));
  const rawWorking = (id: string): string | null => read(workingKey(id));

  const snapshot = (): SavedViewsSnapshot => {
    const raw = read(SAVED_VIEWS_KEY);
    let key = raw ?? "";
    // The working copies take part in the key: a changed one is a changed snapshot.
    let doc: SavedViewsDoc | null = null;
    if (raw !== null) {
      doc = readDoc();
      for (const v of doc.views) key += `\u0000${v.id}=${rawWorking(v.id) ?? ""}`;
    }
    if (cache && cache.key === key) return cache.snap;
    if (!doc) {
      cache = { key, snap: EMPTY };
      return EMPTY;
    }
    const views = ordered(doc);
    const modified = new Set<string>();
    for (const v of views) {
      const w = rawWorking(v.id);
      if (w !== null && isDirty(workingFromRaw(w, v.state, v.id), v.state)) modified.add(v.id);
    }
    const snap: SavedViewsSnapshot = { doc, views, byId: new Map(views.map((v) => [v.id, v])), modified };
    cache = { key, snap };
    return snap;
  };

  const find = (doc: SavedViewsDoc, id: string) => doc.views.find((v) => v.id === id);

  const api = {
    snapshot,
    rawWorking,
    subscribe(cb: () => void): () => void {
      listeners.add(cb);
      const onExternal = (e: Event) => {
        // A keyless storage event (localStorage.clear(), or a bare Event) may have touched any key.
        const key: unknown = (e as Partial<StorageEvent>).key;
        if (e.type === "storage" && typeof key === "string" && key !== SAVED_VIEWS_KEY && !key.startsWith("shards.view.view:")) return;
        cb();
      };
      const win = typeof window !== "undefined" ? window : null;
      win?.addEventListener("storage", onExternal);
      win?.addEventListener(VIEW_STATE_EVENT, onExternal);
      return () => {
        listeners.delete(cb);
        win?.removeEventListener("storage", onExternal);
        win?.removeEventListener(VIEW_STATE_EVENT, onExternal);
      };
    },

    /** The working state of a saved view (its snapshot when it has no working copy). */
    working(id: string): ViewStateV2 | null {
      const v = find(readDoc(), id);
      return v ? workingFromRaw(rawWorking(id), v.state, id) : null;
    },
    writeWorking(id: string, state: ViewStateV2) {
      write(workingKey(id), JSON.stringify(serializeViewState(state)));
      emit();
    },
    isModified(id: string): boolean {
      return snapshot().modified.has(id);
    },

    /** Creates a view and returns its id, or `null` when the document is full. */
    create(name: string, state: ViewStateV2 = DEFAULT_VIEW_STATE): string | null {
      const doc = readDoc();
      if (doc.views.length >= MAX_SAVED_VIEWS) return null;
      const id = newSavedViewId(random, new Set(doc.views.map((v) => v.id)));
      const view: SavedView = { id, name: cleanViewName(name) || DEFAULT_VIEW_NAME, state: parseViewState(state, savedViewId(id)) };
      remove(workingKey(id));
      writeDoc({ ...doc, order: [...doc.order, id], views: [...doc.views, view] });
      return id;
    },
    rename(id: string, name: string): boolean {
      const clean = cleanViewName(name);
      const doc = readDoc();
      const v = find(doc, id);
      if (!v || !clean) return false;
      if (v.name !== clean) writeDoc({ ...doc, views: doc.views.map((x) => (x.id === id ? { ...x, name: clean } : x)) });
      return true;
    },
    /** A copy of the saved snapshot right after the original; returns the new id. */
    duplicate(id: string, name?: string): string | null {
      const doc = readDoc();
      const v = find(doc, id);
      if (!v || doc.views.length >= MAX_SAVED_VIEWS) return null;
      const copyId = newSavedViewId(random, new Set(doc.views.map((x) => x.id)));
      const copy: SavedView = { id: copyId, name: cleanViewName(name ?? `${v.name} copy`) || DEFAULT_VIEW_NAME, state: parseViewState(v.state, savedViewId(copyId)) };
      const at = doc.order.indexOf(id);
      const order = [...doc.order];
      order.splice(at < 0 ? order.length : at + 1, 0, copyId);
      remove(workingKey(copyId));
      writeDoc({ ...doc, order, views: [...doc.views, copy] });
      return copyId;
    },
    remove(id: string): boolean {
      const doc = readDoc();
      if (!find(doc, id)) return false;
      remove(workingKey(id));
      writeDoc({ ...doc, order: doc.order.filter((x) => x !== id), views: doc.views.filter((v) => v.id !== id) });
      return true;
    },
    /** Moves one view up or down the sidebar; returns whether the order changed. */
    move(id: string, delta: -1 | 1): boolean {
      const doc = readDoc();
      const at = doc.order.indexOf(id);
      const to = at + delta;
      if (at < 0 || to < 0 || to >= doc.order.length) return false;
      const order = [...doc.order];
      [order[at], order[to]] = [order[to], order[at]];
      writeDoc({ ...doc, order });
      return true;
    },
    /** Sets the sidebar order; unknown ids drop out and omitted views keep their relative place at the end. */
    setOrder(ids: readonly string[]) {
      const doc = readDoc();
      writeDoc(withOrder(doc, ids));
    },
    /** Saved snapshot := the working copy. The working copy then equals the snapshot. */
    update(id: string): boolean {
      const doc = readDoc();
      const v = find(doc, id);
      if (!v) return false;
      const state = workingFromRaw(rawWorking(id), v.state, id);
      remove(workingKey(id));
      writeDoc({ ...doc, views: doc.views.map((x) => (x.id === id ? { ...x, state: parseViewState(state, savedViewId(id)) } : x)) });
      return true;
    },
    /** Working copy := the saved snapshot. */
    resetWorking(id: string): boolean {
      const v = find(readDoc(), id);
      if (!v) return false;
      write(workingKey(id), JSON.stringify(serializeViewState(v.state)));
      emit();
      return true;
    },
    /**
     * Sets the query of the saved snapshot (`"saved"`, the working copy follows it) or of the
     * working copy only (`"working"`, which marks the view modified when it differs).
     */
    setQuery(id: string, query: string, target: "saved" | "working"): boolean {
      const doc = readDoc();
      const v = find(doc, id);
      if (!v) return false;
      const text = canonicalQuery(query);
      const working = workingFromRaw(rawWorking(id), v.state, id);
      if (target === "working") {
        write(workingKey(id), JSON.stringify(serializeViewState({ ...working, query: text })));
        emit();
        return true;
      }
      const state = { ...v.state, query: text };
      write(workingKey(id), JSON.stringify(serializeViewState({ ...working, query: text })));
      writeDoc({ ...doc, views: doc.views.map((x) => (x.id === id ? { ...x, state } : x)) });
      return true;
    },

    /** A list's working state at `viewStateKey(view)`, read through `parseViewState`. */
    listState(view: ViewId): ViewStateV2 {
      const raw = read(viewStateKey(view));
      if (raw === null) return DEFAULT_VIEW_STATE;
      try {
        return parseViewState(JSON.parse(raw) as unknown, view);
      } catch {
        return DEFAULT_VIEW_STATE;
      }
    },
    /**
     * Saves the list `view` as a new view: its working state with the list's implicit scope, any
     * v1 filters and its own query folded into one query. `include` drops parts to their defaults.
     * Returns the new id.
     */
    saveCurrentAsView(view: ViewId, name: string, ctx: ScopeContext = {}, include: Partial<Record<SavedViewPart, boolean>> = {}): string | null {
      const state = foldFilters(api.listState(view));
      const kept: ViewStateV2 = { ...state, query: mergeQueries(scopeQueryFor(view, ctx), state.query) };
      // A part the operator unchecked starts from its default instead of the list's setting.
      for (const part of SAVED_VIEW_PARTS) if (include[part] === false) Object.assign(kept, { [part]: DEFAULT_VIEW_STATE[part] });
      return api.create(name, kept);
    },

    exportJson(): string {
      const doc = readDoc();
      return JSON.stringify({ v: 1, order: doc.order, views: ordered(doc) }, null, 2);
    },
    /** Never throws. `merge` adds the file's views (fresh ids on collision); `replace` swaps the whole document. */
    importJson(text: string, policy: ImportPolicy = "merge"): ImportResult {
      const fail = (message: string): ImportResult => ({ ok: false, added: 0, skipped: 0, renamedIds: 0, errors: [message] });
      if (typeof text !== "string" || !text.trim()) return fail("Nothing to import: the file is empty");
      if (text.length > MAX_IMPORT_CHARS) return fail("This file is too large to be a views export");
      let raw: unknown;
      try {
        raw = JSON.parse(text);
      } catch {
        return fail("This is not valid JSON");
      }
      if (!isObj(raw) || raw.v !== 1 || !Array.isArray(raw.views)) return fail("This is not a Shards views export (expected {\"v\":1,\"views\":[…]})");

      const errors: string[] = [];
      const doc = policy === "replace" ? { v: 1 as const, order: [], views: [] } : readDoc();
      const taken = new Set(doc.views.map((v) => v.id));
      const orderIn = Array.isArray(raw.order) ? raw.order.filter((x): x is string => typeof x === "string") : [];
      const entries = raw.views.map((entry, index) => ({ entry, index }));
      const rank = (e: { entry: unknown; index: number }) => {
        const at = isObj(e.entry) && typeof e.entry.id === "string" ? orderIn.indexOf(e.entry.id) : -1;
        return at < 0 ? orderIn.length + e.index : at;
      };
      entries.sort((a, b) => rank(a) - rank(b));

      const incoming: unknown[] = [];
      let skipped = 0;
      let renamedIds = 0;
      for (const { entry, index } of entries) {
        if (!isObj(entry)) {
          skipped++;
          errors.push(`Entry ${index + 1} is not a view`);
          continue;
        }
        if (doc.views.length + incoming.length >= MAX_SAVED_VIEWS) {
          skipped++;
          errors.push(`Entry ${index + 1} skipped: at most ${MAX_SAVED_VIEWS} views`);
          continue;
        }
        const usable = typeof entry.id === "string" && /^[A-Za-z0-9_-]{1,64}$/.test(entry.id) && !taken.has(entry.id);
        const id = usable ? (entry.id as string) : newSavedViewId(random, taken);
        if (!usable) renamedIds++;
        taken.add(id);
        incoming.push({ ...entry, id });
      }
      const parsed = parseSavedViews({ v: 1, views: incoming });
      const merged: SavedViewsDoc = { v: 1, order: [...doc.order, ...parsed.order], views: [...doc.views, ...parsed.views] };
      if (parsed.views.length === 0 && skipped === 0 && raw.views.length > 0) errors.push("No usable views in this file");
      if (parsed.views.length > 0) {
        if (policy === "replace") for (const v of readDoc().views) remove(workingKey(v.id));
        writeDoc(merged);
      }
      return { ok: parsed.views.length > 0 || raw.views.length === 0, added: parsed.views.length, skipped, renamedIds, errors };
    },
  };
  return api;
}

export type SavedViewsStore = ReturnType<typeof createSavedViewsStore>;

/** The one store the app uses: localStorage, shared by every hook instance. */
export const savedViews: SavedViewsStore = createSavedViewsStore();

/** Tells every mounted hook that a working key or the document changed outside the store. */
export function announceViewStateChange() {
  if (typeof window !== "undefined") window.dispatchEvent(new Event(VIEW_STATE_EVENT));
}

/* ------------------------------------------------------------------ hooks */

/** The saved views in sidebar order, with their modified markers, plus the store's actions. */
export function useSavedViews(): SavedViewsSnapshot & { store: SavedViewsStore } {
  const snap = useSyncExternalStore(savedViews.subscribe, savedViews.snapshot, emptySnapshot);
  return useMemo(() => ({ ...snap, store: savedViews }), [snap]);
}

/**
 * One saved view's working state at `shards.view.view:<id>`, read synchronously by id so going
 * from view A to view B never shows A's state. `null` state means the id is not a saved view.
 */
export function useSavedViewState(id: string): [ViewStateV2 | null, (next: ViewStateV2 | ((prev: ViewStateV2) => ViewStateV2)) => void] {
  const snap = useSyncExternalStore(savedViews.subscribe, savedViews.snapshot, emptySnapshot);
  const raw = useSyncExternalStore(
    savedViews.subscribe,
    () => savedViews.rawWorking(id),
    () => null,
  );
  const saved = snap.byId.get(id);
  const state = useMemo(() => (saved ? workingFromRaw(raw, saved.state, id) : null), [saved, raw, id]);
  const set = useCallback(
    (next: ViewStateV2 | ((prev: ViewStateV2) => ViewStateV2)) => {
      const cur = savedViews.working(id);
      if (!cur) return;
      savedViews.writeWorking(id, typeof next === "function" ? next(cur) : next);
    },
    [id],
  );
  return [state, set];
}
