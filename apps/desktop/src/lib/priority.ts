/** Priority display config (Todoist mapping P1..P4 → urgent, high, normal, low). */
import type { Priority } from "./types";

export interface PriorityMeta {
  value: Priority;
  short: string;
  label: string;
  /** Tailwind text color class. */
  text: string;
  /** Tailwind border color class (checkbox ring). */
  border: string;
  /** Tailwind background tint class. */
  bg: string;
  /** Solid fill (checked checkbox). */
  fill: string;
  /** SVG stroke class (checkbox hover preview). */
  stroke: string;
  rank: number;
}

/** Priorities are chips and labels only, never colour-coded: every level shares one neutral set. */
const NEUTRAL = {
  text: "text-muted-foreground",
  border: "border-input",
  bg: "bg-transparent",
  fill: "bg-foreground",
  stroke: "stroke-muted-foreground",
} as const;

export const PRIORITY_META: Record<Priority, PriorityMeta> = {
  urgent: {
    value: "urgent",
    short: "P1",
    label: "Urgent",
    ...NEUTRAL,
    rank: 0,
  },
  high: {
    value: "high",
    short: "P2",
    label: "High",
    ...NEUTRAL,
    rank: 1,
  },
  normal: {
    value: "normal",
    short: "P3",
    label: "Normal",
    ...NEUTRAL,
    rank: 2,
  },
  low: {
    value: "low",
    short: "P4",
    label: "Low",
    ...NEUTRAL,
    rank: 3,
  },
};

/** Normalise any stored priority (free-form reads) to a known one; absent → normal. */
export function asPriority(p: string | null | undefined): Priority {
  return p && p in PRIORITY_META ? (p as Priority) : "normal";
}

export const priorityMeta = (p: string | null | undefined) => PRIORITY_META[asPriority(p)];

export const priorityRank = (p: string | null | undefined) => priorityMeta(p).rank;
