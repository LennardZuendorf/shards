/**
 * View state v2 (task-table-views ttv/2): one list's layout, grouping levels, sort keys, query,
 * density and table columns, persisted at `viewStateKey(view)`. Pure: no React, no I/O, no query
 * grammar. `parseViewState` accepts v1 `{group, sort, dir, density, filters}` and v2 and never
 * throws; every field is checked on its own, so a bad or older value resets only that field.
 * `serializeViewState` dual-writes the v1 mirror so a downgrade keeps its grouping and sort.
 */
import { BUCKET_ORDER, type DueBucket } from "./dates";
import { PRIORITIES, type Priority } from "./types";
import { DEFAULT_VIEW_OPTIONS, type Density, type GroupBy, type SortBy, type SortDir, type TaskFilters, type ViewId, type ViewOptions } from "./ui-contract";

/* ----------------------------------------------------------------- types */

export type ViewLayout = "list" | "table" | "board";
/** `GroupBy` plus `status`, which the dimension registry (ttv/4) adds to `GroupBy` itself. */
export type GroupLevel = GroupBy | "status";
export type SortKey = Exclude<SortBy, "manual">;

export interface SortLevel {
  by: SortKey;
  dir: SortDir;
}

export const COLUMN_IDS = ["select", "title", "state", "priority", "owner", "heldBy", "due", "deadline", "labels", "project", "section", "created", "updated"] as const;
export type ColumnId = (typeof COLUMN_IDS)[number];

export interface ColumnState {
  visibility: Record<ColumnId, boolean>;
  /** Every column once, left to right. */
  order: ColumnId[];
  /** Width in px for every column. */
  sizing: Record<ColumnId, number>;
  pinned?: ColumnId[];
}

export interface ViewStateV2 {
  v: 2;
  layout: ViewLayout;
  /** `["default"]` is the view's delivered grouping; `default` and `none` only stand alone. */
  grouping: GroupLevel[];
  /** `[]` means manual order. */
  sorting: SortLevel[];
  /** Canonical filter text; `""` means no filter. */
  query: string;
  density: Density;
  columns: ColumnState;
  /** Deprecated v1 filters, carried until a later unit folds them into `query`. */
  filters?: TaskFilters;
}

/** `ViewStateV2` as written to storage: the v1 `group/sort/dir` mirror rides along. */
export interface SerializedViewState extends ViewStateV2 {
  group: GroupBy;
  sort: SortBy;
  dir: SortDir;
}

/* --------------------------------------------------------------- columns */

export const COLUMN_MIN_WIDTH = 40;
export const COLUMN_MAX_WIDTH = 800;

export const DEFAULT_COLUMN_VISIBILITY: Readonly<Record<ColumnId, boolean>> = {
  select: true,
  title: true,
  state: false,
  priority: true,
  owner: true,
  heldBy: false,
  due: true,
  deadline: false,
  labels: true,
  project: true,
  section: false,
  created: false,
  updated: false,
};

export const DEFAULT_COLUMN_ORDER: readonly ColumnId[] = COLUMN_IDS;

export const DEFAULT_COLUMN_SIZING: Readonly<Record<ColumnId, number>> = {
  select: 40,
  title: 360,
  state: 110,
  priority: 100,
  owner: 130,
  heldBy: 130,
  due: 120,
  deadline: 120,
  labels: 170,
  project: 150,
  section: 140,
  created: 120,
  updated: 120,
};

function defaultColumns(): ColumnState {
  return { visibility: { ...DEFAULT_COLUMN_VISIBILITY }, order: [...DEFAULT_COLUMN_ORDER], sizing: { ...DEFAULT_COLUMN_SIZING } };
}

export const isColumnId = (v: unknown): v is ColumnId => (COLUMN_IDS as readonly unknown[]).includes(v);

/* -------------------------------------------------------------- defaults */

export const DEFAULT_VIEW_STATE: ViewStateV2 = {
  v: 2,
  layout: "list",
  grouping: ["default"],
  sorting: [],
  query: "",
  density: "comfortable",
  columns: defaultColumns(),
};

/* ----------------------------------------------------------------- parse */

const LAYOUTS: readonly ViewLayout[] = ["list", "table", "board"];
const GROUP_LEVELS: readonly GroupLevel[] = ["default", "none", "due", "priority", "project", "section", "assignee", "label", "status"];
const SORT_KEYS: readonly SortKey[] = ["due", "priority", "title", "created", "updated"];

const isObj = (v: unknown): v is Record<string, unknown> => typeof v === "object" && v !== null && !Array.isArray(v);
const strings = (v: unknown): string[] => (Array.isArray(v) ? v.filter((x): x is string => typeof x === "string") : []);
const isDir = (v: unknown): v is SortDir => v === "asc" || v === "desc";
const isSortKey = (v: unknown): v is SortKey => (SORT_KEYS as readonly unknown[]).includes(v);

function parseFilters(raw: unknown): TaskFilters | undefined {
  if (!isObj(raw)) return undefined;
  const out: TaskFilters = {};
  const priority = strings(raw.priority).filter((p): p is Priority => (PRIORITIES as readonly string[]).includes(p));
  if (priority.length) out.priority = priority;
  const due = strings(raw.due).filter((b): b is DueBucket => (BUCKET_ORDER as readonly string[]).includes(b));
  if (due.length) out.due = due;
  const labels = strings(raw.labels);
  if (labels.length) out.labels = labels;
  const assignees = strings(raw.assignees);
  if (assignees.length) out.assignees = assignees;
  if (typeof raw.hasDeadline === "boolean") out.hasDeadline = raw.hasDeadline;
  if (typeof raw.blocked === "boolean") out.blocked = raw.blocked;
  return Object.keys(out).length ? out : undefined;
}

const isProjectView = (view: ViewId) => view.startsWith("project:");

/** Valid levels: known, no repeat, `section` in project views only, `default` and `none` alone at index 0. */
function parseGrouping(raw: unknown, view: ViewId): GroupLevel[] | null {
  if (!Array.isArray(raw) || raw.length === 0) return null;
  const seen = new Set<GroupLevel>();
  for (const [i, level] of raw.entries()) {
    if (!GROUP_LEVELS.includes(level as GroupLevel) || seen.has(level as GroupLevel)) return null;
    if (level === "section" && !isProjectView(view)) return null;
    if ((level === "default" || level === "none") && (i !== 0 || raw.length > 1)) return null;
    seen.add(level as GroupLevel);
  }
  return [...raw] as GroupLevel[];
}

function parseSorting(raw: unknown): SortLevel[] | null {
  if (!Array.isArray(raw)) return null;
  const seen = new Set<SortKey>();
  const out: SortLevel[] = [];
  for (const entry of raw) {
    if (!isObj(entry) || !isSortKey(entry.by) || !isDir(entry.dir) || seen.has(entry.by)) return null;
    seen.add(entry.by);
    out.push({ by: entry.by, dir: entry.dir });
  }
  return out;
}

function parseColumns(raw: unknown): ColumnState {
  const out = defaultColumns();
  if (!isObj(raw)) return out;
  if (isObj(raw.visibility)) {
    for (const id of COLUMN_IDS) {
      const v = raw.visibility[id];
      if (typeof v === "boolean") out.visibility[id] = v;
    }
  }
  out.visibility.title = true;
  if (Array.isArray(raw.order)) {
    const order = [...new Set(raw.order.filter(isColumnId))];
    out.order = [...order, ...COLUMN_IDS.filter((id) => !order.includes(id))];
  }
  if (isObj(raw.sizing)) {
    for (const id of COLUMN_IDS) {
      const w = raw.sizing[id];
      if (typeof w === "number" && Number.isFinite(w) && w >= COLUMN_MIN_WIDTH && w <= COLUMN_MAX_WIDTH) out.sizing[id] = w;
    }
  }
  if (Array.isArray(raw.pinned)) {
    const pinned = [...new Set(raw.pinned.filter(isColumnId))];
    if (pinned.length) out.pinned = pinned;
  }
  return out;
}

function fromV1(raw: Record<string, unknown>, view: ViewId): ViewStateV2 {
  const d = DEFAULT_VIEW_STATE;
  const grouping = GROUP_LEVELS.includes(raw.group as GroupLevel) ? parseGrouping([raw.group], view) : null;
  const dir = isDir(raw.dir) ? raw.dir : "asc";
  const state: ViewStateV2 = {
    v: 2,
    layout: d.layout,
    grouping: grouping ?? [...d.grouping],
    sorting: isSortKey(raw.sort) ? [{ by: raw.sort, dir }] : [],
    query: d.query,
    density: raw.density === "comfortable" || raw.density === "compact" ? raw.density : d.density,
    columns: defaultColumns(),
  };
  const filters = parseFilters(raw.filters);
  if (filters) state.filters = filters;
  return state;
}

function fromV2(raw: Record<string, unknown>, view: ViewId): ViewStateV2 {
  const d = DEFAULT_VIEW_STATE;
  const state: ViewStateV2 = {
    v: 2,
    layout: LAYOUTS.includes(raw.layout as ViewLayout) ? (raw.layout as ViewLayout) : d.layout,
    grouping: parseGrouping(raw.grouping, view) ?? [...d.grouping],
    sorting: parseSorting(raw.sorting) ?? [],
    query: typeof raw.query === "string" ? raw.query : d.query,
    density: raw.density === "comfortable" || raw.density === "compact" ? raw.density : d.density,
    columns: parseColumns(raw.columns),
  };
  const filters = parseFilters(raw.filters);
  if (filters) state.filters = filters;
  return state;
}

/**
 * Stored value → valid state. No `v` (or `v: 1`) is the v1 shape; `v: 2` is v2; any other `v`
 * is a future version and falls back to the defaults. Never throws.
 */
export function parseViewState(raw: unknown, view: ViewId): ViewStateV2 {
  if (!isObj(raw)) return DEFAULT_VIEW_STATE;
  if (raw.v === undefined || raw.v === 1) return fromV1(raw, view);
  if (raw.v === 2) return fromV2(raw, view);
  return DEFAULT_VIEW_STATE;
}

/* ------------------------------------------------------------- serialize */

/** The v1 `group` value for a level path: its first level, or `default` when v1 has no such name. */
function legacyGroup(grouping: readonly GroupLevel[]): GroupBy {
  const first = grouping[0] ?? "default";
  return first === "status" ? "default" : first;
}

/** Storage form: the v2 fields plus the legacy `group`, `sort` and `dir` mirror. */
export function serializeViewState(state: ViewStateV2): SerializedViewState {
  const first = state.sorting[0];
  return {
    ...state,
    group: legacyGroup(state.grouping),
    sort: first ? first.by : "manual",
    dir: first ? first.dir : "asc",
  };
}

/* -------------------------------------------------------------- adapters */

/** v1 options as a v2 state (layout, query and columns at their defaults). */
export function viewStateFromLegacyOptions(options: ViewOptions, view: ViewId): ViewStateV2 {
  return parseViewState({ ...options }, view);
}

/** The v1 options a v2 state maps to; `status` grouping and the query have no v1 form. */
export function toLegacyOptions(state: ViewStateV2): ViewOptions {
  const first = state.sorting[0];
  return {
    group: legacyGroup(state.grouping),
    sort: first ? first.by : DEFAULT_VIEW_OPTIONS.sort,
    dir: first ? first.dir : DEFAULT_VIEW_OPTIONS.dir,
    density: state.density,
    filters: state.filters ? { ...state.filters } : {},
  };
}

/** The layout and grouping `shards.project.<id>.layout` seeds on a view's first read. */
export function layoutFromLegacyProjectLayout(raw: unknown): { layout: ViewLayout; grouping: GroupLevel[] } {
  if (raw === "board-section") return { layout: "board", grouping: ["section"] };
  if (raw === "board-status") return { layout: "board", grouping: ["status"] };
  return { layout: "list", grouping: ["default"] };
}

/* ----------------------------------------------------------------- dirty */

function sortKeys(v: unknown): unknown {
  if (Array.isArray(v)) return v.map(sortKeys);
  if (!isObj(v)) return v;
  const out: Record<string, unknown> = {};
  for (const k of Object.keys(v).sort()) if (v[k] !== undefined) out[k] = sortKeys(v[k]);
  return out;
}

function canonical(state: ViewStateV2): string {
  const { filters, columns, ...rest } = state;
  const { pinned, ...cols } = columns;
  const canon = {
    ...rest,
    columns: pinned?.length ? { ...cols, pinned } : cols,
    ...(filters && Object.keys(filters).length ? { filters } : {}),
  };
  return JSON.stringify(sortKeys(canon));
}

/** Whether the working state differs from the saved one, ignoring key order and empty optionals. */
export function isDirty(working: ViewStateV2, saved: ViewStateV2): boolean {
  return canonical(working) !== canonical(saved);
}

/* ----------------------------------------------------------- saved views */

export const SAVED_VIEWS_KEY = "shards.views";

export interface SavedView {
  id: string;
  name: string;
  state: ViewStateV2;
}

export interface SavedViewsDoc {
  v: 1;
  /** Ids in sidebar order; every view appears once. */
  order: string[];
  views: SavedView[];
}

export const DEFAULT_VIEW_NAME = "Untitled view";

const SAVED_ID = /^[A-Za-z0-9_-]{1,64}$/;
const ID_ALPHABET = "0123456789abcdefghijklmnopqrstuvwxyz";

/** `v-` plus 8 base-36 characters; `taken` ids get a numeric suffix. `random` is injectable for tests. */
export function newSavedViewId(random: () => number = Math.random, taken?: ReadonlySet<string>): string {
  let base = "v-";
  for (let i = 0; i < 8; i++) {
    const r = random();
    const n = Number.isFinite(r) ? Math.floor(r * ID_ALPHABET.length) : 0;
    base += ID_ALPHABET[Math.min(ID_ALPHABET.length - 1, Math.max(0, n))];
  }
  let id = base;
  for (let n = 2; taken?.has(id); n++) id = `${base}-${n}`;
  return id;
}

/** `view:<id>`, the ViewId of a saved view's working copy. */
export const savedViewId = (id: string): ViewId => `view:${id}`;

/**
 * Stored `shards.views` → a valid doc. A view without a usable id is dropped, a repeated id keeps
 * the first, a bad name or state resets alone, and `order` is repaired to list every view once.
 */
export function parseSavedViews(raw: unknown): SavedViewsDoc {
  if (!isObj(raw) || raw.v !== 1 || !Array.isArray(raw.views)) return { v: 1, order: [], views: [] };
  const views: SavedView[] = [];
  const seen = new Set<string>();
  for (const entry of raw.views) {
    if (!isObj(entry) || typeof entry.id !== "string" || !SAVED_ID.test(entry.id) || seen.has(entry.id)) continue;
    seen.add(entry.id);
    const name = typeof entry.name === "string" ? entry.name.trim() : "";
    views.push({ id: entry.id, name: name || DEFAULT_VIEW_NAME, state: parseViewState(entry.state, savedViewId(entry.id)) });
  }
  const order = [...new Set(strings(raw.order).filter((id) => seen.has(id)))];
  for (const v of views) if (!order.includes(v.id)) order.push(v.id);
  return { v: 1, order, views };
}
