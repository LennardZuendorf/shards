/**
 * A project-shaped list (Inbox or a project): an unsectioned head, one group per section with
 * a header menu (add task, rename, move, remove), "Add section", and an optional completed group.
 *
 * Section names and their order (empty sections included) live in the project note's
 * frontmatter (`sections:`) through `host_project_update`, so agents, the CLI and every device
 * see them; a rename or removal is one host call that also rewrites every task's `section`.
 * The Inbox has no note (nor do older hosts have the tool): there sections come from task values
 * and an empty one lives in memory only (see `useSectionStore`). Collapsed state is per viewer.
 */
import { ArrowDownIcon, ArrowUpIcon, CheckIcon, EllipsisIcon, PencilIcon, Trash2Icon } from "lucide-react";
import { ShardsGlyph } from "@/components/shared/ShardsIcon";
import { useEffect, useMemo, useRef, useState } from "react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuSeparator, DropdownMenuTrigger } from "@/components/ui/dropdown-menu";
import type { Task } from "@/lib/types";
import type { TaskFilters, ViewId, ViewOptions } from "@/lib/ui-contract";
import { cn } from "@/lib/utils";
import { withFiltersQuery, type GroupContext } from "@/lib/view-options";
import { viewStateFromLegacyOptions, type ViewStateV2 } from "@/lib/view-state";
import { sectionGroups } from "./group-specs";
import { countTopLevel } from "./model";
import { useSectionStore } from "./section-store";
import { TaskList, type TaskGroupSpec } from "./TaskList";
import { useTaskViewModel, type ViewStatePatch } from "./useTaskTable";
import { useUnsaved } from "@/lib/unsaved";

export interface SectionedListProps {
  /** `null` = Inbox. */
  project: string | null;
  tasks: Task[];
  completed?: Task[] | null;
  storageKey: string;
  /** Display options (R43) as the menus read them; absent = the delivered sections and manual order. */
  options?: ViewOptions;
  /** The engine state (`useViewOptions().state`); absent = derived from `options`. */
  state?: ViewStateV2;
  setState?: (patch: ViewStatePatch) => void;
  ctx?: GroupContext;
  /** Clears filters from the filtered-to-zero state (R44). */
  onFilters?: (f: TaskFilters) => void;
}

export function SectionedList({ project, tasks, completed, storageKey, options, state, setState, ctx, onFilters }: SectionedListProps) {
  const store = useSectionStore(project, tasks);
  const [renaming, setRenaming] = useState<string | null>(null);
  const [adding, setAdding] = useState(false);

  const base = useMemo(() => sectionGroups(tasks, store.sections, project, completed), [tasks, store.sections, project, completed]);
  const order = store.sections;
  const groups = base.filter((g) => g.key.startsWith("s:")).map((g) => ({ section: g.key.slice(2), tasks: g.tasks }));

  const move = (name: string, delta: number) => {
    const next = [...order];
    const i = next.indexOf(name);
    const j = i + delta;
    if (i < 0 || j < 0 || j >= next.length) return;
    [next[i], next[j]] = [next[j], next[i]];
    store.setOrder(next);
  };

  const rename = (from: string, to: string) => {
    const name = to.trim();
    setRenaming(null);
    if (!name || name === from) return;
    if (groups.some((g) => g.section === name)) {
      toast.error(`A section “${name}” already exists`);
      return;
    }
    store.rename(from, name);
  };

  const remove = (name: string) => {
    const n = tasks.filter((t) => (t.section ?? "") === name).length;
    store.remove(name);
    if (n) toast.success(`Removed section “${name}”`, { description: `${n} task${n > 1 ? "s" : ""} moved to the top of the list.` });
  };

  const addSection = (name: string) => {
    const n = name.trim();
    setAdding(false);
    if (!n) return;
    if (groups.some((g) => g.section === n)) {
      toast.error(`A section “${n}” already exists`);
      return;
    }
    store.setOrder([...order, n]);
  };

  // Header controls read the latest handlers, so the delivered specs change only with their data.
  const act = useRef({ move, rename, remove });
  useEffect(() => {
    act.current = { move, rename, remove };
  });

  // The delivered specs (group-specs.ts) plus the section header controls.
  const delivered: TaskGroupSpec[] = useMemo(
    () =>
      base.map((spec) => {
        if (!spec.key.startsWith("s:")) return spec;
        const section = spec.key.slice(2);
        if (!section) return spec;
        return {
          ...spec,
          title: renaming === section ? <InlineName initial={section} onDone={(v) => act.current.rename(section, v ?? section)} /> : section,
          collapsible: renaming !== section,
          actions: (
            <SectionMenu
              onRename={() => setRenaming(section)}
              onRemove={() => act.current.remove(section)}
              onMove={(d) => act.current.move(section, d)}
              count={countTopLevel(spec.tasks)}
            />
          ),
        };
      }),
    [base, renaming],
  );
  const view: ViewId = project ? `project:${project}` : "inbox";
  const engineState = useMemo(
    () => state ?? (options ? withFiltersQuery(viewStateFromLegacyOptions(options, view)) : undefined),
    [state, options, view],
  );
  const sections = store.sections;
  const engineCtx = useMemo(() => ({ ...ctx, sections }), [ctx, sections]);
  const model = useTaskViewModel({ delivered, storageKey, state: engineState, setState, ctx: engineCtx });
  const custom = (engineState?.grouping[0] ?? "default") !== "default";

  return (
    <div>
      <TaskList
        groups={delivered}
        model={model}
        storageKey={storageKey}
        rowProps={{ showProject: false, density: options?.density }}
        onBeforeDrop={store.ensurePersisted}
        filters={options && onFilters ? { value: options.filters, onChange: onFilters } : undefined}
      />
      {!custom && (
      <div className="-mt-8 pb-12">
        {adding ? (
          <div className="mt-6 flex items-center gap-2">
            <InlineName initial="" placeholder="Name this section" onDone={(v) => (v === null ? setAdding(false) : addSection(v))} />
          </div>
        ) : (
          <button
            type="button"
            onClick={() => setAdding(true)}
            className="group/sec mt-4 flex w-full items-center gap-3 py-1 text-[13px] font-medium text-foreground opacity-60 transition-opacity hover:opacity-100 focus-visible:opacity-100"
          >
            <span className="h-px flex-1 bg-border" />
            <span className="inline-flex items-center gap-1.5">
              <ShardsGlyph.add className="size-3.5" /> Add section
            </span>
            <span className="h-px flex-1 bg-border" />
          </button>
        )}
      </div>
      )}
    </div>
  );
}

function SectionMenu({ onRename, onRemove, onMove, count }: { onRename: () => void; onRemove: () => void; onMove: (delta: number) => void; count: number }) {
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <Button variant="ghost" size="icon-xs" aria-label="Section actions" className="text-muted-foreground opacity-0 group-hover/gh:opacity-100 focus-visible:opacity-100 data-[state=open]:opacity-100">
          <EllipsisIcon />
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end" className="w-48">
        <DropdownMenuItem onSelect={onRename} className="gap-2">
          <PencilIcon /> Rename section
        </DropdownMenuItem>
        <DropdownMenuItem onSelect={() => onMove(-1)} className="gap-2">
          <ArrowUpIcon /> Move up
        </DropdownMenuItem>
        <DropdownMenuItem onSelect={() => onMove(1)} className="gap-2">
          <ArrowDownIcon /> Move down
        </DropdownMenuItem>
        <DropdownMenuSeparator />
        <DropdownMenuItem variant="destructive" onSelect={onRemove} className="gap-2">
          <Trash2Icon /> {count ? "Remove section (keep tasks)" : "Remove section"}
        </DropdownMenuItem>
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

/** Inline name editor for sections. `onDone(null)` = cancelled. */
export function InlineName({ initial, onDone, placeholder }: { initial: string; onDone: (v: string | null) => void; placeholder?: string }) {
  const [v, setV] = useState(initial);
  useUnsaved("section-name", v.trim() !== initial.trim());
  const done = useRef(false);
  const finish = (val: string | null) => {
    if (done.current) return;
    done.current = true;
    onDone(val);
  };
  return (
    <span className="flex flex-1 items-center gap-1.5" onClick={(e) => e.stopPropagation()}>
      <input
        autoFocus
        value={v}
        placeholder={placeholder}
        onChange={(e) => setV(e.target.value)}
        onKeyDown={(e) => {
          e.stopPropagation();
          if (e.key === "Enter") finish(v);
          if (e.key === "Escape") finish(null);
        }}
        onBlur={() => finish(v.trim() ? v : null)}
        className={cn("h-7 min-w-0 flex-1 rounded-md border bg-background px-2 text-[14px] font-semibold outline-none focus-visible:border-ring focus-visible:ring-2 focus-visible:ring-ring")}
      />
      <Button size="icon-xs" variant="ghost" aria-label="Save" onMouseDown={(e) => e.preventDefault()} onClick={() => finish(v)}>
        <CheckIcon />
      </Button>
    </span>
  );
}
