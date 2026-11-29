/**
 * The data half of a task group: everything a view-options pipeline can transform, persist or
 * test without React. The renderer-side half (`GroupDecor`: ReactNode title, actions, empty
 * state) lives in `TaskList.tsx`, which composes both into `TaskGroupSpec`.
 */
import type { TaskUpdateArgs } from "@/lib/api";
import type { Task } from "@/lib/types";
import type { ComposerDefaults } from "./TaskComposer";

export interface GroupDef {
  key: string;
  /** Plain-text header; omit for a headerless group (e.g. the unsectioned head of a project). */
  title?: string;
  tasks: Task[];
  /** Root ordering (default manual). */
  compare?: (a: Task, b: Task) => number;
  /** Inline composer defaults; `null`/absent hides the composer. */
  addDefaults?: ComposerDefaults | null;
  addLabel?: string;
  /** Dragging within the group writes `order`. */
  reorder?: boolean;
  /** What dropping a task from another group into this one writes (null = refuse). */
  dropArgs?: (t: Task) => TaskUpdateArgs | null;
  /** Collapsible header (default true when there is a title). */
  collapsible?: boolean;
  /** Start collapsed; the viewer's toggle is still remembered. */
  defaultCollapsed?: boolean;
  /** Muted header tone (e.g. empty day). */
  dim?: boolean;
  /** Header accent (e.g. overdue red). */
  tone?: "default" | "danger";
  /** Plain-text name for screen readers when the rendered title is not a string. */
  label?: string;
  /** View options leave this group as delivered, at the end (delegated, completed). */
  fixed?: boolean;
  /** Shown only while dragging, as a "Move to <group>" drop zone (empty custom groups). */
  dropZoneOnly?: boolean;
}

/** A header is collapsible unless the group says otherwise, and only when it has a title. */
export function isCollapsible(def: { collapsible?: boolean; title?: unknown }): boolean {
  return def.collapsible ?? !!def.title;
}

/**
 * The persisted set records a toggle away from the group's default, so a key in the set means
 * "not the default state".
 */
export function isGroupCollapsed(def: { collapsible?: boolean; title?: unknown; key: string; defaultCollapsed?: boolean }, stored: ReadonlySet<string>): boolean {
  return isCollapsible(def) && stored.has(def.key) !== !!def.defaultCollapsed;
}

/** Whether the stored set must contain the key for the group to show as `collapsed` (default inverted). */
export function storedForCollapsed(def: { defaultCollapsed?: boolean }, collapsed: boolean): boolean {
  return collapsed !== !!def.defaultCollapsed;
}
