/**
 * The View popover on task list views (R43): Layout, Group by as an ordered list of levels (up to
 * three, outermost first), Sort by as an ordered list of keys (up to three, the first is primary)
 * and Density, remembered per view. A non-default choice puts a dot on the trigger; any sort key
 * says that manual order (drag-reorder, ⌥↑/⌥↓) is off.
 *
 * With `state` and `setState` (the view's `ViewStateV2`) the lists are full; without them the menu
 * edits the v1 `options` through `onChange`, which holds one level and one key.
 */
import { ArrowDownIcon, ArrowUpIcon, ChevronDownIcon, ChevronUpIcon, SlidersHorizontalIcon, XIcon } from "lucide-react";
import { ShardsGlyph } from "@/components/shared/ShardsIcon";
import { Button } from "@/components/ui/button";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import type { Density, GroupBy, SortBy, ViewOptions } from "@/lib/ui-contract";
import { DEFAULT_VIEW_OPTIONS } from "@/lib/ui-contract";
import { cn } from "@/lib/utils";
import {
  addGroupLevel,
  addSortKey,
  DEFAULT_VIEW_STATE,
  groupLevelChoices,
  isLegacySortKey,
  MAX_GROUP_LEVELS,
  MAX_SORT_KEYS,
  moveGroupLevel,
  nextGroupLevel,
  nextSortKey,
  removeGroupLevel,
  removeSortKey,
  setGroupLevel,
  setSortKey,
  sortKeyChoices,
  toggleSortDir,
  type GroupLevel,
  type SortKey,
  type SortLevel,
  type ViewStateV2,
} from "@/lib/view-state";
import type { ViewStatePatch } from "./useTaskTable";

const GROUP_LABEL: Record<Exclude<GroupLevel, "default">, string> = {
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
  due: "Due date",
  deadline: "Deadline",
  priority: "Priority",
  title: "Title",
  who: "Who",
  owner: "Owner",
  heldBy: "Held by",
  section: "Section",
  created: "Created",
  updated: "Updated",
};

export interface DisplayMenuProps {
  options: ViewOptions;
  onChange: (patch: Partial<ViewOptions>) => void;
  /** The view's engine state (`useViewOptions().state`); with `setState` the menu edits several levels and keys. */
  state?: ViewStateV2;
  setState?: (patch: ViewStatePatch) => void;
  /** What the view groups by when left alone, e.g. "Sections" or "Days". */
  defaultLabel: string;
  /** Offer Section grouping and sorting (project views). */
  sections?: boolean;
  children?: React.ReactNode;
}

interface Edit {
  layout?: ViewStateV2["layout"];
  grouping?: GroupLevel[];
  sorting?: SortLevel[];
  density?: Density;
}

function Section({ label, children }: { label: string; children: React.ReactNode }) {
  return (
    <div className="space-y-2" role="group" aria-label={label}>
      <div className="text-[13px] text-muted-foreground">{label}</div>
      {children}
    </div>
  );
}

const iconButton = "text-muted-foreground";

export function DisplayMenu({ options, onChange, state, setState, defaultLabel, sections, children }: DisplayMenuProps) {
  const multi = !!state && !!setState;
  const scope = { sections };
  const grouping: GroupLevel[] = state ? state.grouping : [options.group];
  const sorting: SortLevel[] = state ? state.sorting : options.sort === "manual" ? [] : [{ by: options.sort, dir: options.dir }];
  const density = state ? state.density : options.density;
  const maxLevels = multi ? MAX_GROUP_LEVELS : 1;
  const maxKeys = multi ? MAX_SORT_KEYS : 1;

  const d = DEFAULT_VIEW_STATE;
  const layoutChanged = !!children && state?.layout !== d.layout;
  const changed = layoutChanged || grouping.length !== 1 || grouping[0] !== d.grouping[0] || sorting.length > 0 || density !== d.density;
  const sorted = sorting.length > 0;

  const apply = (edit: Edit) => {
    if (state && setState) {
      setState(edit);
      return;
    }
    const patch: Partial<ViewOptions> = {};
    if (edit.grouping) patch.group = (edit.grouping[0] ?? DEFAULT_VIEW_OPTIONS.group) as GroupBy;
    if (edit.sorting) {
      const first = edit.sorting[0];
      patch.sort = (first ? first.by : DEFAULT_VIEW_OPTIONS.sort) as SortBy;
      patch.dir = first ? first.dir : DEFAULT_VIEW_OPTIONS.dir;
    }
    if (edit.density) patch.density = edit.density;
    onChange(patch);
  };

  const levelChoices = (i: number) => groupLevelChoices(grouping, i, scope).filter((g) => multi || g !== "status");
  const keyChoices = (i: number) => sortKeyChoices(sorting, i, scope).filter((k) => multi || isLegacySortKey(k));
  const canAddLevel = grouping.length < maxLevels && nextGroupLevel(grouping, scope) !== null;
  const canAddKey = sorting.length < maxKeys && (multi ? nextSortKey(sorting, scope) !== null : keyChoices(sorting.length).length > 0);
  const standalone = grouping[0] === "default" || grouping[0] === "none";

  const addKey = () => {
    if (multi) return apply({ sorting: addSortKey(sorting, scope) });
    const by = keyChoices(sorting.length)[0];
    if (by) apply({ sorting: [{ by, dir: "asc" }] });
  };

  return (
    <>
    {/* The layout switch sits beside the title; everything else is behind View. */}
    {children}
    <Popover>
      <PopoverTrigger asChild>
        <Button variant="ghost" size="sm" aria-label="View options" className="relative text-muted-foreground" data-display-trigger="">
          <SlidersHorizontalIcon /> <span >View</span>
          {changed && <span aria-hidden className="absolute top-1 right-1 size-1.5 rounded-full bg-foreground" data-active-dot="" />}
        </Button>
      </PopoverTrigger>
      <PopoverContent align="end" className="max-h-(--radix-popover-content-available-height) w-[min(22rem,calc(100vw-2rem))] overflow-y-auto space-y-4 rounded-(--radius-sheet) p-(--task-popover-pad)" data-display-menu="">
        <Section label="Group by">
          {grouping.map((level, i) => (
            <div key={i} className="flex items-center gap-1" data-group-level={i + 1}>
              <span aria-hidden className="w-4 shrink-0 text-center font-mono text-xs text-muted-foreground tabular-nums">
                {i + 1}
              </span>
              <Select value={level} onValueChange={(v) => apply({ grouping: setGroupLevel(grouping, i, v as GroupLevel, scope) })}>
                <SelectTrigger size="sm" className="min-w-0 flex-1" aria-label={`Group by level ${i + 1}`}>
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  {levelChoices(i).map((g) => (
                    <SelectItem key={g} value={g}>
                      {g === "default" ? `Default (${defaultLabel})` : GROUP_LABEL[g]}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
              {grouping.length > 1 && (
                <>
                  <Button variant="ghost" size="icon-sm" className={iconButton} disabled={i === 0} aria-label={`Move level ${i + 1} up`} onClick={() => apply({ grouping: moveGroupLevel(grouping, i, -1) })}>
                    <ChevronUpIcon />
                  </Button>
                  <Button
                    variant="ghost"
                    size="icon-sm"
                    className={iconButton}
                    disabled={i === grouping.length - 1}
                    aria-label={`Move level ${i + 1} down`}
                    onClick={() => apply({ grouping: moveGroupLevel(grouping, i, 1) })}
                  >
                    <ChevronDownIcon />
                  </Button>
                </>
              )}
              {(grouping.length > 1 || !standalone) && (
                <Button variant="ghost" size="icon-sm" className={iconButton} aria-label={`Remove level ${i + 1}`} onClick={() => apply({ grouping: removeGroupLevel(grouping, i) })}>
                  <XIcon />
                </Button>
              )}
            </div>
          ))}
          {multi && (
            <Button
              variant="ghost"
              size="xs"
              className="text-muted-foreground"
              disabled={!canAddLevel}
              title={standalone ? "Choose a grouping first" : canAddLevel ? undefined : "No more levels"}
              onClick={() => apply({ grouping: addGroupLevel(grouping, scope) })}
            >
              <ShardsGlyph.add /> Add level
            </Button>
          )}
        </Section>
        <Section label="Sort by">
          {sorting.map((level, i) => (
            <div key={level.by} className="flex items-center gap-1" data-sort-key={i + 1}>
              <span aria-hidden className="w-4 shrink-0 text-center font-mono text-xs text-muted-foreground tabular-nums">
                {i + 1}
              </span>
              <Select value={level.by} onValueChange={(v) => apply({ sorting: setSortKey(sorting, i, v as SortKey, scope) })}>
                <SelectTrigger size="sm" className="min-w-0 flex-1" aria-label={`Sort by key ${i + 1}`}>
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  {keyChoices(i).map((k) => (
                    <SelectItem key={k} value={k}>
                      {SORT_LABEL[k]}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
              <Button
                variant="ghost"
                size="icon-sm"
                className={iconButton}
                aria-label={level.dir === "asc" ? `Key ${i + 1} ascending; switch to descending` : `Key ${i + 1} descending; switch to ascending`}
                onClick={() => apply({ sorting: toggleSortDir(sorting, i) })}
              >
                {level.dir === "asc" ? <ArrowUpIcon /> : <ArrowDownIcon />}
              </Button>
              <Button variant="ghost" size="icon-sm" className={iconButton} aria-label={`Remove sort key ${i + 1}`} onClick={() => apply({ sorting: removeSortKey(sorting, i) })}>
                <XIcon />
              </Button>
            </div>
          ))}
          {sorting.length === 0 && <p className="px-1 text-[13px] text-foreground">Manual</p>}
          <Button variant="ghost" size="xs" className="text-muted-foreground" disabled={!canAddKey} onClick={addKey}>
            <ShardsGlyph.add /> Add sort
          </Button>
        </Section>
        <div className="flex items-center justify-between gap-3">
          <span className="text-[13px] text-muted-foreground">Density</span>
          <ToggleGroup
            type="single"
            size="sm"
            variant="outline"
            value={density}
            onValueChange={(v) => v && apply({ density: v as Density })}
            aria-label="Density"
          >
            <ToggleGroupItem value="comfortable" className="px-2.5 text-xs">
              Comfortable
            </ToggleGroupItem>
            <ToggleGroupItem value="compact" className="px-2.5 text-xs">
              Compact
            </ToggleGroupItem>
          </ToggleGroup>
        </div>
        {sorted && (
          <p className={cn("rounded-md bg-muted px-2.5 py-1.5 text-xs text-muted-foreground")} data-manual-off="">
            Manual order is off while sorted
          </p>
        )}
        {changed && (
          <Button variant="ghost" size="xs" className="text-muted-foreground" onClick={() => apply({ ...(layoutChanged && { layout: d.layout }), grouping: [...d.grouping], sorting: [], density: d.density })}>
            Reset to defaults
          </Button>
        )}
      </PopoverContent>
    </Popover>
    </>
  );
}
