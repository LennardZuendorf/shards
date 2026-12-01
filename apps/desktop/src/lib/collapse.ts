/**
 * The persisted collapse sets of a task list (task-table-views ttv/7). Pure: every toggle returns a
 * new set. A group set stores the groups toggled away from their default (`defaultCollapsed`
 * inverts the meaning of membership); the parent set stores collapsed parent task ids.
 */
import { isCollapsible, isGroupCollapsed, storedForCollapsed } from "@/components/task/group-def";

export { isCollapsible, isGroupCollapsed };

/** One list's collapsed groups, keyed by its storage key. */
export const groupCollapseKey = (storageKey: string): string => `shards.collapsed.${storageKey}`;

/** Collapsed parents are shared by every list. */
export const PARENT_COLLAPSE_KEY = "shards.collapsed.parents";

export interface CollapseSets {
  groups: ReadonlySet<string>;
  parents: ReadonlySet<string>;
}

type GroupLike = { collapsible?: boolean; title?: unknown; key: string; defaultCollapsed?: boolean };

export const isParentCollapsed = (taskId: string, stored: ReadonlySet<string>): boolean => stored.has(taskId);

function withMember(stored: ReadonlySet<string>, key: string, member: boolean): ReadonlySet<string> {
  if (stored.has(key) === member) return stored;
  const next = new Set(stored);
  if (member) next.add(key);
  else next.delete(key);
  return next;
}

/** The set that shows `def` as `collapsed`; unchanged (same set) when it already does. */
export function setGroupCollapsed(stored: ReadonlySet<string>, def: GroupLike, collapsed: boolean): ReadonlySet<string> {
  if (!isCollapsible(def)) return stored;
  return withMember(stored, def.key, storedForCollapsed(def, collapsed));
}

export function toggleGroupCollapsed(stored: ReadonlySet<string>, def: GroupLike): ReadonlySet<string> {
  return setGroupCollapsed(stored, def, !isGroupCollapsed(def, stored));
}

export function setParentCollapsed(stored: ReadonlySet<string>, taskId: string, collapsed: boolean): ReadonlySet<string> {
  return withMember(stored, taskId, collapsed);
}

export function toggleParentCollapsed(stored: ReadonlySet<string>, taskId: string): ReadonlySet<string> {
  return withMember(stored, taskId, !stored.has(taskId));
}
