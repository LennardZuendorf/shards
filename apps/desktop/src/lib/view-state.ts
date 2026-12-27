/**
 * View state v2 (task-table-views ttv/2): one list's layout, grouping levels, sort keys, query,
 * density and table columns, persisted at `viewStateKey(view)`. Pure: no React, no I/O, no query
 * grammar. `parseViewState` accepts v1 `{group, sort, dir, density, filters}` and v2 and never
 * throws; every field is checked on its own, so a bad or older value resets only that field.
 * `serializeViewState` dual-writes the v1 mirror so a downgrade keeps its grouping and sort.
 */
import { BUCKET_ORDER, type DueBucket } from "./dates";
import { isProjectIcon, type ProjectIcon } from "./shards-icons";
import { PRIORITIES, type Priority } from "./types";
import type { SortKey as ColumnSortKey } from "./task-columns";
import { DEFAULT_VIEW_OPTIONS, type Density, type GroupBy, type SortBy, type SortDir, type TaskFilters, type ViewId, type ViewOptions } from "./ui-contract";

/* ----------------------------------------------------------------- types */

export type ViewLayout = "list" | "table" | "board";
/** `GroupBy` plus `status`, which the dimension registry (ttv/4) adds to `GroupBy` itself. */
export type GroupLevel = GroupBy | "status";
/** Every key the column model can sort by; the v1 mirror writes only the `LegacySortKey` subset. */
export type SortKey = ColumnSortKey;
export type LegacySortKey = Exclude<SortBy, "manual">;

export interface SortLevel {
  by: SortKey;
  dir: SortDir;
}

export const COLUMN_IDS = ["select", "id", "title", "state", "who", "due", "priority", "labels", "owner", "heldBy", "deadline", "project", "section", "created", "updated"] as const;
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
  id: true,
  title: true,
  state: true,
  who: true,
  due: true,
  priority: true,
  labels: true,
  owner: false,
  heldBy: false,
  deadline: false,
  project: false,
  section: false,
  created: false,
  updated: false,
};

export const DEFAULT_COLUMN_ORDER: readonly ColumnId[] = COLUMN_IDS;

export const DEFAULT_COLUMN_SIZING: Readonly<Record<ColumnId, number>> = {
  select: 40,
  id: 80,
  title: 360,
  state: 92,
  who: 112,
  due: 176,
  priority: 80,
  labels: 140,
  owner: 130,
  heldBy: 130,
  deadline: 120,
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
/** Pinned equal to `task-columns` `SORT_KEYS` by `view-state.test.ts`. */
export const SORT_KEYS: readonly SortKey[] = ["title", "who", "due", "priority", "owner", "heldBy", "deadline", "section", "created", "updated"];
export const LEGACY_SORT_KEYS: readonly LegacySortKey[] = ["due", "priority", "title", "created", "updated"];

const isObj = (v: unknown): v is Record<string, unknown> => typeof v === "object" && v !== null && !Array.isArray(v);
const strings = (v: unknown): string[] => (Array.isArray(v) ? v.filter((x): x is string => typeof x === "string") : []);
const isDir = (v: unknown): v is SortDir => v === "asc" || v === "desc";
const isSortKey = (v: unknown): v is SortKey => (SORT_KEYS as readonly unknown[]).includes(v);
export const isLegacySortKey = (v: unknown): v is LegacySortKey => (LEGACY_SORT_KEYS as readonly unknown[]).includes(v);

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

/**
 * A saved view's path with its invalid levels dropped one by one (unknown, repeated, `section`, a
 * `default` or `none` that does not stand alone), so a project list grouped by section and
 * priority keeps its priority level. `null` when no level is left.
 */
function repairGrouping(raw: readonly unknown[]): GroupLevel[] | null {
  const levels: GroupLevel[] = [];
  for (const level of raw) {
    if (!GROUP_LEVELS.includes(level as GroupLevel) || levels.includes(level as GroupLevel) || level === "section") continue;
    levels.push(level as GroupLevel);
  }
  const rest = levels.filter((l) => l !== "default" && l !== "none");
  const out = rest.length > 0 ? rest : levels.slice(0, 1);
  return out.length > 0 ? out : null;
}

/** Valid levels: known, no repeat, `section` in project views only, `default` and `none` alone at index 0. */
function parseGrouping(raw: unknown, view: ViewId): GroupLevel[] | null {
  if (!Array.isArray(raw) || raw.length === 0) return null;
  if (view.startsWith("view:")) return repairGrouping(raw);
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

/**
 * The column defaults before the Id and Who columns. Every view state stored all columns, so an
 * old value equal to these was never a choice and takes the new default.
 */
const BEFORE_WHO = {
  order: ["select", "title", "state", "priority", "owner", "heldBy", "due", "deadline", "labels", "project", "section", "created", "updated"],
  shown: ["select", "title", "priority", "owner", "due", "labels", "project"],
  sizing: { select: 40, title: 360, state: 110, priority: 100, owner: 130, heldBy: 130, due: 120, deadline: 120, labels: 170, project: 150, section: 140, created: 120, updated: 120 } as Partial<Record<ColumnId, number>>,
};

/** Old stored columns with every untouched value dropped, `id` and `who` placed if the order was changed. */
function fromBeforeWho(raw: Record<string, unknown>): Record<string, unknown> {
  const order = Array.isArray(raw.order) ? raw.order.filter(isColumnId) : [];
  // Stored values always listed every column; a shorter list is not one of them.
  if (order.length < BEFORE_WHO.order.length || order.includes("who")) return raw;
  const changed = <T>(source: unknown, old: (id: ColumnId) => T | undefined) =>
    Object.fromEntries(Object.entries(isObj(source) ? source : {}).filter(([id, v]) => isColumnId(id) && v !== old(id)));
  let next: ColumnId[] | undefined;
  if (order.join() !== BEFORE_WHO.order.join()) {
    next = [...order];
    next.splice(next.indexOf("title"), 0, "id");
    next.splice(next.indexOf("state") + 1 || next.length, 0, "who");
  }
  return {
    order: next,
    visibility: changed(raw.visibility, (id) => BEFORE_WHO.shown.includes(id)),
    sizing: changed(raw.sizing, (id) => BEFORE_WHO.sizing[id]),
    // The pinned prefix reaches the title, which now sits behind the Id.
    // Headers follow this array's order and cells the column order, so `id` goes before `title`.
    pinned: Array.isArray(raw.pinned) ? raw.pinned.flatMap((id) => (id === "title" ? ["id", "title"] : [id])) : raw.pinned,
  };
}

function parseColumns(stored: unknown): ColumnState {
  const out = defaultColumns();
  if (!isObj(stored)) return out;
  const raw = fromBeforeWho(stored);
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
    sorting: isLegacySortKey(raw.sort) ? [{ by: raw.sort, dir }] : [],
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

/** The primary sort level v1 can express: the first level whose key has a v1 name. */
function legacySort(sorting: readonly SortLevel[]): { by: LegacySortKey; dir: SortDir } | undefined {
  for (const s of sorting) if (isLegacySortKey(s.by)) return { by: s.by, dir: s.dir };
  return undefined;
}

/** Storage form: the v2 fields plus the legacy `group`, `sort` and `dir` mirror. */
export function serializeViewState(state: ViewStateV2): SerializedViewState {
  const first = legacySort(state.sorting);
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
  const first = legacySort(state.sorting);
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

/* ----------------------------------------------------- display menu edits */

export const MAX_GROUP_LEVELS = 3;
export const MAX_SORT_KEYS = 3;

/** Dimensions a grouping level can take, in menu order; `default` and `none` only stand alone. */
export const GROUP_CHOICES: readonly GroupLevel[] = ["due", "priority", "project", "section", "assignee", "label", "status"];
/** Sort keys in menu order. */
export const SORT_CHOICES: readonly SortKey[] = ["due", "deadline", "priority", "title", "who", "owner", "heldBy", "section", "created", "updated"];

export interface MenuScope {
  /** A project view: `section` is a dimension and a sort key there. */
  sections?: boolean;
}

const isStandalone = (level: GroupLevel | undefined) => level === "default" || level === "none";

/** What level `index` can be: its own value, the dimensions no other level uses, and at level 1 `default` and `none`. */
export function groupLevelChoices(grouping: readonly GroupLevel[], index: number, scope: MenuScope = {}): GroupLevel[] {
  const used = new Set(grouping.filter((_, i) => i !== index));
  const own = grouping[index];
  const out: GroupLevel[] = index === 0 ? ["default", "none"] : [];
  for (const g of GROUP_CHOICES) if ((g !== "section" || scope.sections) && (g === own || !used.has(g))) out.push(g);
  return out;
}

/** Level `index` set to `level`; `default` and `none` replace the whole path, and a level another one holds is refused. */
export function setGroupLevel(grouping: readonly GroupLevel[], index: number, level: GroupLevel, scope: MenuScope = {}): GroupLevel[] {
  if (index < 0 || index >= Math.max(grouping.length, 1) || !groupLevelChoices(grouping, index, scope).includes(level)) return [...grouping];
  if (isStandalone(level)) return [level];
  const next = isStandalone(grouping[0]) ? [] : [...grouping];
  next[index] = level;
  return next;
}

/** The dimension "Add level" would append, or `null` when the path is full, standalone or out of dimensions. */
export function nextGroupLevel(grouping: readonly GroupLevel[], scope: MenuScope = {}): GroupLevel | null {
  if (grouping.length >= MAX_GROUP_LEVELS || isStandalone(grouping[0])) return null;
  return GROUP_CHOICES.find((g) => (g !== "section" || scope.sections) && !grouping.includes(g)) ?? null;
}

export function addGroupLevel(grouping: readonly GroupLevel[], scope: MenuScope = {}): GroupLevel[] {
  const next = nextGroupLevel(grouping, scope);
  return next ? [...grouping, next] : [...grouping];
}

/** Without level `index`; the last level going away leaves the view's delivered grouping. */
export function removeGroupLevel(grouping: readonly GroupLevel[], index: number): GroupLevel[] {
  if (index < 0 || index >= grouping.length) return [...grouping];
  const next = grouping.filter((_, i) => i !== index);
  return next.length ? next : ["default"];
}

export function moveGroupLevel(grouping: readonly GroupLevel[], index: number, delta: -1 | 1): GroupLevel[] {
  const to = index + delta;
  if (index < 0 || index >= grouping.length || to < 0 || to >= grouping.length) return [...grouping];
  const next = [...grouping];
  [next[index], next[to]] = [next[to] as GroupLevel, next[index] as GroupLevel];
  return next;
}

/** What sort level `index` can be: its own key and every key no other level uses. */
export function sortKeyChoices(sorting: readonly SortLevel[], index: number, scope: MenuScope = {}): SortKey[] {
  const used = new Set(sorting.filter((_, i) => i !== index).map((s) => s.by));
  const own = sorting[index]?.by;
  return SORT_CHOICES.filter((k) => (k !== "section" || scope.sections) && (k === own || !used.has(k)));
}

export function nextSortKey(sorting: readonly SortLevel[], scope: MenuScope = {}): SortKey | null {
  if (sorting.length >= MAX_SORT_KEYS) return null;
  return sortKeyChoices(sorting, sorting.length, scope)[0] ?? null;
}

export function addSortKey(sorting: readonly SortLevel[], scope: MenuScope = {}): SortLevel[] {
  const by = nextSortKey(sorting, scope);
  return by ? [...sorting, { by, dir: "asc" }] : [...sorting];
}

export function setSortKey(sorting: readonly SortLevel[], index: number, by: SortKey, scope: MenuScope = {}): SortLevel[] {
  const cur = sorting[index];
  if (!cur || !sortKeyChoices(sorting, index, scope).includes(by)) return [...sorting];
  return sorting.map((s, i) => (i === index ? { by, dir: s.dir } : s));
}

export function toggleSortDir(sorting: readonly SortLevel[], index: number): SortLevel[] {
  return sorting.map((s, i) => (i === index ? { by: s.by, dir: s.dir === "asc" ? "desc" : "asc" } : s));
}

export function removeSortKey(sorting: readonly SortLevel[], index: number): SortLevel[] {
  return sorting.filter((_, i) => i !== index);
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
  /** Optional shard icon (device-local); absent or invalid → the `view` glyph. */
  icon?: ProjectIcon;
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
    const view: SavedView = { id: entry.id, name: name || DEFAULT_VIEW_NAME, state: parseViewState(entry.state, savedViewId(entry.id)) };
    if (isProjectIcon(entry.icon)) view.icon = entry.icon;
    views.push(view);
  }
  const order = [...new Set(strings(raw.order).filter((id) => seen.has(id)))];
  for (const v of views) if (!order.includes(v.id)) order.push(v.id);
  return { v: 1, order, views };
}
