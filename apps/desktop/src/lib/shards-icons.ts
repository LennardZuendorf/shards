/**
 * Shards domain icons (brand v3): 24 grid, stroke 1.5, round caps/joins, no fill.
 * Stored as typed shape data so they render as JSX, never as injected markup.
 * Only `claim` has an accent part (carnelian).
 */

export type IconShape =
  | { tag: "circle"; attrs: { cx: string; cy: string; r: string }; acc?: true }
  | { tag: "rect"; attrs: { x: string; y: string; width: string; height: string; rx: string }; acc?: true }
  | { tag: "path"; attrs: { d: string }; acc?: true };

export const SHARDS_ICONS = {
  task: [
    { tag: "circle", attrs: { cx: "12", cy: "12", r: "8" } },
  ],
  done: [
    { tag: "circle", attrs: { cx: "12", cy: "12", r: "8" } },
    { tag: "path", attrs: { d: "M8.5 12.2l2.4 2.4 4.6-5" } },
  ],
  claim: [
    { tag: "rect", attrs: { x: "3.5", y: "7", width: "13", height: "13", rx: "3" } },
    { tag: "path", attrs: { d: "M15.5 3.5H20.5V8.5Z" }, acc: true },
  ],
  release: [
    { tag: "rect", attrs: { x: "3.5", y: "7", width: "13", height: "13", rx: "3" } },
    { tag: "path", attrs: { d: "M20.5 9.5V3.5h-6M20.5 3.5l-5 5" } },
  ],
  ready: [
    { tag: "circle", attrs: { cx: "12", cy: "12", r: "8" } },
    { tag: "path", attrs: { d: "M10.5 9v6l4.5-3z" } },
  ],
  blocked: [
    { tag: "rect", attrs: { x: "2.5", y: "9", width: "7.5", height: "6", rx: "2" } },
    { tag: "rect", attrs: { x: "14", y: "9", width: "7.5", height: "6", rx: "2" } },
    { tag: "path", attrs: { d: "M11 6.5l2 11" } },
  ],
  waiting: [
    { tag: "path", attrs: { d: "M7 3.5h10M7 20.5h10M8 3.5v2.5l4 6 4-6V3.5M8 20.5V18l4-6 4 6v2.5" } },
  ],
  graph: [
    { tag: "circle", attrs: { cx: "6", cy: "6", r: "2.5" } },
    { tag: "circle", attrs: { cx: "18", cy: "12", r: "2.5" } },
    { tag: "circle", attrs: { cx: "6", cy: "18", r: "2.5" } },
    { tag: "path", attrs: { d: "M8.3 7.2l7.4 3.6M8.3 16.8l7.4-3.6" } },
  ],
  agent: [
    { tag: "rect", attrs: { x: "4", y: "8", width: "16", height: "12", rx: "4" } },
    { tag: "path", attrs: { d: "M12 4v4M9 13.5v1M15 13.5v1" } },
  ],
  human: [
    { tag: "circle", attrs: { cx: "12", cy: "8", r: "3.5" } },
    { tag: "path", attrs: { d: "M5 20c.8-3.5 3.6-5.5 7-5.5s6.2 2 7 5.5" } },
  ],
  memory: [
    { tag: "path", attrs: { d: "M7 3.5h10a1 1 0 0 1 1 1v16l-6-4-6 4v-16a1 1 0 0 1 1-1z" } },
  ],
  note: [
    { tag: "path", attrs: { d: "M6 3.5h8l4 4v13H6z" } },
    { tag: "path", attrs: { d: "M14 3.5v4h4M9 12h6M9 15.5h6" } },
  ],
  scratch: [
    { tag: "path", attrs: { d: "M4 20l1-4L16 5l3 3L8 19z" } },
    { tag: "path", attrs: { d: "M14 7l3 3" } },
  ],
  asset: [
    { tag: "rect", attrs: { x: "3.5", y: "4.5", width: "17", height: "15", rx: "3" } },
    { tag: "circle", attrs: { cx: "9", cy: "10", r: "1.6" } },
    { tag: "path", attrs: { d: "M4 17l5-4.5 4 3.5 3-2.5 4 3.5" } },
  ],
  vault: [
    { tag: "path", attrs: { d: "M3.5 7a2 2 0 0 1 2-2h4l2 2.5h7a2 2 0 0 1 2 2V17a2 2 0 0 1-2 2h-13a2 2 0 0 1-2-2z" } },
  ],
  cli: [
    { tag: "rect", attrs: { x: "3", y: "4.5", width: "18", height: "15", rx: "3" } },
    { tag: "path", attrs: { d: "M7 10l3 2-3 2M12.5 15H17" } },
  ],
  mcp: [
    { tag: "path", attrs: { d: "M9 3.5v4M15 3.5v4M6.5 7.5h11v3a5.5 5.5 0 0 1-11 0zM12 16v4.5" } },
  ],
  app: [
    { tag: "rect", attrs: { x: "3", y: "4.5", width: "18", height: "15", rx: "3" } },
    { tag: "path", attrs: { d: "M3 9h18M9 9v10.5" } },
  ],
  search: [
    { tag: "circle", attrs: { cx: "10.5", cy: "10.5", r: "6" } },
    { tag: "path", attrs: { d: "M15 15l5 5" } },
  ],
  today: [
    { tag: "rect", attrs: { x: "3.5", y: "5", width: "17", height: "15", rx: "3" } },
    { tag: "path", attrs: { d: "M3.5 10h17M8 3v4M16 3v4" } },
    { tag: "circle", attrs: { cx: "12", cy: "15", r: "1.3" } },
  ],
  upcoming: [
    { tag: "rect", attrs: { x: "3.5", y: "5", width: "17", height: "15", rx: "3" } },
    { tag: "path", attrs: { d: "M3.5 10h17M8 3v4M16 3v4M10.5 13l3 2-3 2" } },
  ],
  recur: [
    { tag: "path", attrs: { d: "M19 8.5A7.5 7.5 0 0 0 5.5 9M5 15.5A7.5 7.5 0 0 0 18.5 15" } },
    { tag: "path", attrs: { d: "M19 4.5v4h-4M5 19.5v-4h4" } },
  ],
  due: [
    { tag: "circle", attrs: { cx: "12", cy: "12", r: "8" } },
    { tag: "path", attrs: { d: "M12 7.5V12l3 2" } },
  ],
  project: [
    { tag: "path", attrs: { d: "M12 3.5l8.5 8.5-8.5 8.5L3.5 12z" } },
  ],
  label: [
    { tag: "path", attrs: { d: "M3.5 4.5h8l9 9-7 7-9-9z" } },
    { tag: "circle", attrs: { cx: "8", cy: "9", r: "1.3" } },
  ],
  focus: [
    { tag: "path", attrs: { d: "M4 9V5.5A1.5 1.5 0 0 1 5.5 4H9M15 4h3.5A1.5 1.5 0 0 1 20 5.5V9M20 15v3.5a1.5 1.5 0 0 1-1.5 1.5H15M9 20H5.5A1.5 1.5 0 0 1 4 18.5V15" } },
  ],
  sync: [
    { tag: "path", attrs: { d: "M7 18.5a4.5 4.5 0 0 1-.5-9 6 6 0 0 1 11.5 1.5 3.75 3.75 0 0 1-.5 7.5z" } },
  ],
  add: [
    { tag: "path", attrs: { d: "M12 5v14M5 12h14" } },
  ],
  inbox: [
    { tag: "path", attrs: { d: "M3.5 14l2-5.5h13l2 5.5v4.5a1 1 0 0 1-1 1h-15a1 1 0 0 1-1-1zM3.5 14H9a3 3 0 0 0 6 0h5.5" } },
    { tag: "path", attrs: { d: "M12 3.5l2.2 1.8-.8 2.7h-2.8l-.8-2.7z" } },
  ],
  settings: [
    { tag: "path", attrs: { d: "M10 3.5l8 3 2 8-6.5 6-8-3-1.5-8z" } },
    { tag: "circle", attrs: { cx: "12", cy: "12", r: "2.5" } },
  ],
  view: [
    { tag: "path", attrs: { d: "M12 3.5l7.5 5-1.5 9.5-6 2.5-6.5-4 .5-8z" } },
    { tag: "path", attrs: { d: "M12 3.5l-1 8 7 6.5M11 11.5l-5.5 4" } },
  ],
} as const satisfies Record<string, readonly IconShape[]>;

export type ShardsIconName = keyof typeof SHARDS_ICONS;

/** The eight project shard icons, in picker order. */
export const PROJECT_ICONS = ["whole", "scar", "split", "flake", "facet", "cluster", "edge", "chip"] as const;
export type ProjectIcon = (typeof PROJECT_ICONS)[number];

export function isProjectIcon(v: unknown): v is ProjectIcon {
  return typeof v === "string" && (PROJECT_ICONS as readonly string[]).includes(v);
}

/**
 * Project and saved-view markers: eight neutral line shards (24 grid, stroke 1.5), kept apart from
 * SHARDS_ICONS (the 31 domain/UI set). None has an accent part.
 */
export const PROJECT_SHARDS = {
  whole: [{ tag: "path", attrs: { d: "M14.5 3.5l.8 2.6q-1.2 2.8 1.6 4.6l2.6 6.8L5 20.5l1.3-8.5z" } }],
  scar: [
    { tag: "path", attrs: { d: "M12 3.5l7 5.5-2 10.5-10 1L4.5 11z" } },
    { tag: "path", attrs: { d: "M12 3.5l-1.5 5 2 2.5-1.5 3" } },
  ],
  split: [
    { tag: "path", attrs: { d: "M4 8l6-3.5-.8 15L4.5 17.5z" } },
    { tag: "path", attrs: { d: "M13 5l6.5 4.5-1 9-5.7 1z" } },
  ],
  flake: [{ tag: "path", attrs: { d: "M12 4c3 3 5 7 4 12.5-.3 1.7-1.2 3-2 4-2.6-.8-5-4.5-5.5-8 0-3 1.5-6.5 3.5-8.5z" } }],
  facet: [
    { tag: "path", attrs: { d: "M10 3.5l8 4 1.5 9-8 4L4.5 14z" } },
    { tag: "path", attrs: { d: "M10 3.5l1.5 7-7 3.5M11.5 10.5l8 6" } },
  ],
  cluster: [
    { tag: "path", attrs: { d: "M6 4.5l4 1-1 4.5-4.5-.5z" } },
    { tag: "path", attrs: { d: "M14.5 9.5l5 2-2 5-5-1z" } },
    { tag: "path", attrs: { d: "M5.5 14.5l4.5 1-1 5-4.5-1.5z" } },
  ],
  edge: [{ tag: "path", attrs: { d: "M15 3.5l1.5 3.5-5.5 13.5L8.5 18z" } }],
  chip: [{ tag: "path", attrs: { d: "M12 8.5l4 3-1.5 4-4.5.5-1-4z" } }],
} as const satisfies Record<ProjectIcon, readonly IconShape[]>;
