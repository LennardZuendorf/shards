/**
 * The Table layout (task-table-views ttv/15): the engine's rows (`useTaskViewModel`) as a native
 * table. Columns, sort, visibility, order, widths and pinning come from the TanStack instance and
 * persist through `ViewStateV2.columns`; rows select, open and multi-select like `TaskRow` and
 * register with the selection store like `TaskList`. Reorder is keyboard only (no row drag).
 */
import { EllipsisIcon } from "lucide-react";
import { useSignalSource } from "../signals";
import { Fragment, memo, useEffect, useId, useMemo, useState, type CSSProperties, type Ref } from "react";
import { openTask, useDetail } from "@/app/detail";
import { Checkbox } from "@/components/ui/checkbox";
import { ContextMenu, ContextMenuContent, ContextMenuTrigger } from "@/components/ui/context-menu";
import { DropdownMenu, DropdownMenuContent, DropdownMenuTrigger } from "@/components/ui/dropdown-menu";
import { Table, TableBody, TableHeader } from "@/components/ui/table";
import { useVirtualRows, VIRTUAL_THRESHOLD } from "@/components/shared/virtual-rows";
import { useMemberMap } from "@/lib/hooks";
import { columnSpec } from "@/lib/task-columns";
import type { TaskRowItem } from "@/lib/task-pipeline";
import type { Project } from "@/lib/types";
import { cn } from "@/lib/utils";
import { filtersActive } from "@/lib/view-options";
import { DEFAULT_COLUMN_SIZING, type ColumnId } from "@/lib/view-state";
import { useTaskActions } from "../actions";
import { FilteredToZero } from "../FilterChips";
import { useOpenIds, useProjectMap } from "../hooks";
import {
  clearMulti,
  clearVisibleOrder,
  completeAnimated,
  multiIds,
  rangeTo,
  registerPlaces,
  registerTasks,
  select,
  setVisibleOrder,
  startEditing,
  toggleMulti,
  unregisterTasks,
  useCursorRows,
  useHasSelection,
  useIsCompleting,
  useIsEditing,
  useIsMultiSelected,
  useIsPicking,
  useIsSelected,
  useMultiCount,
  useRegisterRow,
  type RowPlace,
} from "../selection";
import { TaskMenuItems } from "../TaskMenu";
import { RowPickerPopover } from "../TaskRow";
import type { TaskListProps } from "../TaskList";
import { useTaskViewModel } from "../useTaskTable";
import { Cell, type CellContext } from "./cells";
import { ColumnMenu } from "./ColumnMenu";
import { GROUP_L1_HEIGHT, GroupRow, HEADER_HEIGHT } from "./GroupRow";
import { HeaderCell } from "./HeaderCell";
import { ariaLevels, copyRows, groupTops, needsTreegrid, pinnedOffsets, rowState } from "./table-state";

export type TaskTableProps = TaskListProps;

/** The trailing column: the column menu in the header, row actions in the body. */
const ACTIONS_WIDTH = 32;
/** What the flexible title keeps before the table scrolls sideways. */
const TITLE_ROOM = 200;

interface ShownColumn {
  id: ColumnId;
  label: string;
  width: number;
  /** Sticky left offset when pinned. */
  left?: number;
}

export function TaskTable(props: TaskTableProps) {
  return props.model ? <TaskTableBody {...props} model={props.model} /> : <DerivedTaskTable {...props} />;
}

function DerivedTaskTable(props: TaskTableProps) {
  const model = useTaskViewModel({ delivered: props.groups, storageKey: props.storageKey });
  return <TaskTableBody {...props} model={model} />;
}

function TaskTableBody({ model, rowProps, static: staticProp, className, onBeforeDrop, sorted: sortedProp, filters }: TaskTableProps & { model: NonNullable<TaskListProps["model"]> }) {
  const { table, pipeline, state, toggleGroup, toggleParent } = model;
  const isStatic = !!staticProp || pipeline.copies;
  const rows = pipeline.rows;
  const density = rowProps?.density ?? state.density;
  const openIds = useOpenIds();
  const projects = useProjectMap();
  const [draft, setDraft] = useState<{ id: ColumnId; width: number } | null>(null);

  // Every shown row's place, for the keyboard structure edits in TaskView (⌥↑/↓, Tab, ⇧Tab).
  useEffect(() => {
    const entries: [string, RowPlace][] = pipeline.places.map(([id, p]) => [
      id,
      { siblings: p.siblings, manual: p.manual && !isStatic, sorted: sortedProp ?? p.sorted, parent: p.parent, children: p.children, beforeWrite: onBeforeDrop },
    ]);
    return registerPlaces(entries);
  }, [pipeline.places, isStatic, onBeforeDrop, sortedProp]);

  const source = useId();
  const pool = useMemo(() => {
    const m = new Map<string, TaskRowItem["task"]>();
    for (const leaf of pipeline.leaves) for (const t of leaf.tasks) m.set(t.id, t);
    return [...m.values()];
  }, [pipeline.leaves]);
  // Only rows on screen carry the view's signal.
  const onScreen = useMemo(() => rows.flatMap((r) => (r.kind === "task" ? [r.task] : [])), [rows]);
  useSignalSource(onScreen);
  useEffect(() => {
    registerTasks(source, pool);
    return () => unregisterTasks(source);
  }, [source, pool]);
  useEffect(() => {
    setVisibleOrder(source, pipeline.visibleTaskIds);
    return () => clearVisibleOrder(source);
  }, [source, pipeline.visibleTaskIds]);

  const leafColumns = table.getVisibleLeafColumns();
  const shown: ShownColumn[] = useMemo(() => {
    const cols = leafColumns.map((c) => {
      const id = c.id as ColumnId;
      return { id, label: columnSpec(id)?.label ?? id, width: draft?.id === id ? draft.width : c.getSize(), pinned: c.getIsPinned() === "left" };
    });
    const offsets = pinnedOffsets(cols);
    return cols.map(({ id, label, width }) => ({ id, label, width, left: offsets.get(id) }));
  }, [leafColumns, draft]);
  // The title takes the room that is left, unless someone set its width.
  const fluid = (c: ShownColumn) => c.id === "title" && c.width === DEFAULT_COLUMN_SIZING.title && draft?.id !== c.id;
  const total = shown.reduce((s, c) => s + (fluid(c) ? TITLE_ROOM : c.width), 0) + ACTIONS_WIDTH;
  const multiSort = state.sorting.length > 1;

  const treegrid = needsTreegrid(rows);
  const levels = useMemo(() => ariaLevels(rows), [rows]);
  const copies = useMemo(() => copyRows(rows), [rows]);
  const tops = useMemo(() => groupTops(rows, levels, HEADER_HEIGHT, GROUP_L1_HEIGHT), [rows, levels]);
  const colSpan = shown.length + 1;

  // A long table scrolls inside its own container and mounts a window of rows.
  const indexOf = useMemo(() => {
    const m = new Map<string, number>();
    rows.forEach((r, i) => r.kind === "task" && !m.has(r.taskId) && m.set(r.taskId, i));
    return m;
  }, [rows]);
  const cursor = useCursorRows(indexOf);
  const { setAnchor, virtualised, rows: drawn, tail, measure: measureRow } = useVirtualRows({
    count: rows.length,
    enabled: rows.length > VIRTUAL_THRESHOLD,
    estimate: ESTIMATED_ROW,
    getKey: (i) => rows[i]?.id ?? String(i),
    scroller: (body) => body.closest<HTMLElement>("[data-virtual-scroll]"),
    // The sticky headers of the first row in view stay mounted above it.
    keep: (start) => {
      const sticky: (number | undefined)[] = [];
      for (let i = 0; i <= start && i < rows.length; i++) {
        if (rows[i]?.kind !== "group") continue;
        if ((levels[i] ?? 1) <= 1) sticky.splice(0, sticky.length, i);
        else sticky[1] = i;
      }
      return [...cursor, ...sticky.filter((i) => i !== undefined)];
    },
  });
  const spacer = (height: number) => (
    <tr aria-hidden="true">
      <td colSpan={colSpan} className="p-0" style={{ height }} />
    </tr>
  );

  if (filters && filtersActive(filters.value) && !pipeline.leaves.some((l) => l.tasks.length > 0)) {
    return <FilteredToZero filters={filters.value} onChange={filters.onChange} />;
  }

  const stickyStyle = (c: ShownColumn): CSSProperties | undefined => (c.left === undefined ? undefined : { position: "sticky", left: c.left });
  // The default width is what marks the title as filling the room, so a set width steps off it.
  const resize = (id: ColumnId, width: number) =>
    table.setColumnSizing((s) => ({ ...s, [id]: id === "title" && width === DEFAULT_COLUMN_SIZING.title ? width + 1 : width }));

  return (
    <Table
      role={treegrid ? "treegrid" : undefined}
      aria-label="Tasks"
      aria-rowcount={treegrid || virtualised ? rows.length + 1 : undefined}
      data-density={density}
      data-task-table=""
      containerProps={{ "data-zoom-horizontal-scroll-ok": "", "data-virtual-scroll": "" }}
      containerClassName={cn("@container/tt -mx-(--task-gutter) max-h-[calc(100dvh-12rem)] w-auto min-w-0 scroll-px-[min(var(--task-row-inset),var(--task-gutter))] scroll-pt-[calc(var(--task-head-h)+var(--task-gh1-h)+var(--task-gh2-h))] overflow-auto border-t border-border px-[min(var(--task-row-inset),var(--task-gutter))] pb-10", className)}
      className="table-fixed border-separate border-spacing-0"
      style={{ width: `max(100%, ${total}px)` }}
    >
      <colgroup>
        {shown.map((c) => (
          <col key={c.id} style={fluid(c) ? undefined : { width: c.width }} />
        ))}
        <col style={shown.some(fluid) ? { width: ACTIONS_WIDTH } : undefined} />
      </colgroup>
      <TableHeader className="[&_tr]:border-0">
        <tr aria-rowindex={treegrid || virtualised ? 1 : undefined}>
          {table.getHeaderGroups()[0]?.headers.map((h) => {
            const c = shown.find((s) => s.id === h.column.id);
            if (!c) return null;
            const sticky = c.left !== undefined;
            return (
              <HeaderCell
                key={c.id}
                column={h.column}
                label={c.label}
                width={c.width}
                fluid={fluid(c)}
                multiSort={multiSort}
                onDraft={(id, width) => setDraft(width === null ? null : { id, width })}
                onResize={resize}
                style={stickyStyle(c)}
                // The title header lines up with the title text, past the completion circle.
                className={cn(sticky && "z-30", c.id === "select" && "px-0 text-center", c.id === "title" && "pl-[calc(var(--task-cell-px)+1.5rem)]")}
              >
                {c.id === "select" ? <SelectAll ids={pipeline.visibleTaskIds} /> : undefined}
              </HeaderCell>
            );
          })}
          <th scope="col" className="sticky top-0 z-20 h-(--task-head-h) border-b border-border bg-card pr-1 text-right align-middle">
            <ColumnMenu table={table} columns={state.columns} />
          </th>
        </tr>
      </TableHeader>
      <TableBody ref={setAnchor} className="[&_tr:last-child]:border-0">
        {drawn.map(({ index: i, gap }) => {
          const r = rows[i];
          if (!r) return null;
          const aria = { level: treegrid ? levels[i] : undefined, rowIndex: treegrid || virtualised ? i + 2 : undefined };
          const measure = { index: virtualised ? i : undefined, ref: measureRow };
          const row =
            r.kind === "group" ? (
              <GroupRow {...measure} row={r} colSpan={colSpan} level={levels[i] ?? 1} top={tops[i] ?? HEADER_HEIGHT} aria={aria} onToggle={() => toggleGroup(r.group.key)} />
            ) : (
              <TableTaskRow
                {...measure}
              row={r}
              columns={shown}
              copy={copies.has(r.id)}
              treegrid={treegrid}
              ariaLevel={aria.level}
              ariaRowIndex={aria.rowIndex}
              project={r.task.project ? (projects.get(r.task.project) ?? null) : null}
              openIds={openIds}
              toggleParent={toggleParent}
            />
            );
          return (
            <Fragment key={r.id}>
              {gap > 0 && spacer(gap)}
              {row}
            </Fragment>
          );
        })}
        {tail > 0 && spacer(tail)}
      </TableBody>
    </Table>
  );
}

/* ---------------------------------------------------------- select all */

function SelectAll({ ids }: { ids: readonly string[] }) {
  useMultiCount();
  const picked = multiIds().filter((id) => ids.includes(id)).length;
  const all = ids.length > 0 && picked === ids.length;
  return (
    <span className="flex items-center justify-center">
      <Checkbox
        aria-label="Select all tasks"
        className={cn(SELECT_BOX, "data-[state=indeterminate]:border-primary data-[state=indeterminate]:bg-primary dark:data-[state=indeterminate]:bg-primary data-[state=indeterminate]:text-primary-foreground data-[state=indeterminate]:[&_svg]:hidden data-[state=indeterminate]:before:h-[1.5px] data-[state=indeterminate]:before:w-2 data-[state=indeterminate]:before:rounded-full data-[state=indeterminate]:before:bg-current")}
        checked={all ? true : picked > 0 ? "indeterminate" : false}
        disabled={ids.length === 0}
        onClick={(e) => {
          e.preventDefault();
          clearMulti();
          if (all) return;
          const first = ids[0];
          const last = ids[ids.length - 1];
          if (!first || !last) return;
          select(first);
          rangeTo(last);
        }}
      />
    </span>
  );
}

/* ----------------------------------------------------------------- row */

interface TableTaskRowProps {
  row: TaskRowItem;
  columns: readonly ShownColumn[];
  /** A label copy of a task shown above: never the tab stop. */
  copy: boolean;
  treegrid: boolean;
  ariaLevel?: number;
  ariaRowIndex?: number;
  project: Project | null;
  openIds: ReadonlySet<string>;
  toggleParent: (id: string) => void;
  ref?: Ref<HTMLTableRowElement>;
  index?: number;
}

/** The compact row height; measured once mounted. */
const ESTIMATED_ROW = 36;

/** One line at the compact row height, with a hairline to the next row. */
const cellBase = "h-(--task-row-h-compact) border-b border-border py-0 align-middle text-[13px] transition-colors duration-(--dur-instant) group-hover/tr:bg-(--task-row-hover)";

/** The square selection box, apart from the round completion circle. */
const SELECT_BOX = "rounded-[5px] border-[1.5px] dark:bg-transparent";

const TableTaskRow = memo(function TableTaskRow({ row, columns, copy, treegrid, ariaLevel, ariaRowIndex, project, openIds, toggleParent, ref, index }: TableTaskRowProps) {
  const task = row.task;
  const actions = useTaskActions();
  const members = useMemberMap();
  const { isOpen } = useDetail();
  const selected = useIsSelected(task.id);
  const picked = useIsMultiSelected(task.id);
  const anySelected = useHasSelection();
  const picking = useIsPicking();
  const editing = useIsEditing(task.id);
  const completing = useIsCompleting(task.id);
  const [menuOpen, setMenuOpen] = useState(false);
  useRegisterRow(task);

  const done = task.status === "done" || task.status === "cancelled";
  const open = isOpen("task", task.id);
  const raised = selected || open || picked;
  const kindOf = (id: string) => members.get(id)?.kind;
  const ctx: CellContext = {
    row,
    task,
    state: rowState(task, openIds, kindOf),
    project,
    members,
    actions,
    checked: done || completing,
    editing,
    copy,
    stateShown: columns.some((c) => c.id === "state"),
    dueShown: columns.some((c) => c.id === "due"),
    deadlineShown: columns.some((c) => c.id === "deadline"),
    onCheck: () => (done ? actions.reopen(task) : completeAnimated(task, actions.complete)),
    onToggleParent: () => toggleParent(task.id),
    onEditDone: () => startEditing(null),
  };
  const pad = "px-(--task-cell-px)";
  const tdClass = cn(cellBase, raised && "bg-(--task-row-selected) group-hover/tr:bg-(--task-row-selected) first:rounded-l-lg last:rounded-r-lg");

  const tr = (
    <tr
      ref={ref}
      data-index={index}
      data-task-row={task.id}
      data-row-id={row.id}
      data-selected={selected || undefined}
      data-picked={picked || undefined}
      aria-label={task.title}
      aria-current={selected ? "true" : undefined}
      aria-level={ariaLevel}
      aria-rowindex={ariaRowIndex}
      aria-expanded={treegrid && row.subtaskCount > 0 ? !row.collapsed : undefined}
      tabIndex={copy ? -1 : selected || !anySelected ? 0 : -1}
      onFocus={(e) => {
        if (e.target === e.currentTarget) select(task.id);
      }}
      onKeyDown={(e) => {
        if (e.target !== e.currentTarget || editing) return;
        if (e.key === " ") {
          e.preventDefault();
          openTask(task.id);
        }
      }}
      onClick={(e) => {
        if (e.metaKey || e.ctrlKey) {
          e.preventDefault();
          toggleMulti(task.id);
          return;
        }
        if (e.shiftKey) {
          e.preventDefault();
          window.getSelection()?.removeAllRanges();
          rangeTo(task.id);
          return;
        }
        clearMulti();
        select(task.id);
        if (!editing) openTask(task.id);
      }}
      onDoubleClick={(e) => {
        e.preventDefault();
        startEditing(task.id);
      }}
      className={cn(
        "group/tr cursor-default outline-none focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-ring",
        done && "text-muted-foreground",
        completing && !task.recur && "animate-out fade-out-0 fill-mode-forwards [animation-delay:250ms] [animation-duration:350ms]",
      )}
    >
      {columns.map((c) => {
        const sticky = c.left !== undefined;
        const style: CSSProperties | undefined = sticky ? { position: "sticky", left: c.left } : undefined;
        if (c.id === "select") {
          return (
            <td key={c.id} style={style} className={cn(tdClass, "px-0 text-center", sticky && "z-[5] bg-card")}>
              <span className="flex items-center justify-center">
                <Checkbox
                  aria-label={`Select “${task.title}”`}
                  // Shown on the row in use and while anything is picked.
                  className={cn(SELECT_BOX, !picking && !selected && "opacity-0 group-hover/tr:opacity-100 group-focus-within/tr:opacity-100 [@media(hover:none)]:opacity-100")}
                  checked={picked}
                  tabIndex={-1}
                  onClick={(e) => {
                    e.preventDefault();
                    e.stopPropagation();
                    if (e.shiftKey) rangeTo(task.id);
                    else toggleMulti(task.id);
                  }}
                />
              </span>
            </td>
          );
        }
        return (
          <td key={c.id} data-cell={c.id} style={style} className={cn(tdClass, pad, "relative overflow-hidden", c.id === "title" ? "text-foreground" : "text-muted-foreground", sticky && "z-[5] bg-card", raised && sticky && "bg-(--task-row-selected)")}>
            <Cell id={c.id} ctx={ctx} />
            {/* The anchor fills the title cell, so the picker opens below or above the row, never on it. */}
            {c.id === "title" && !copy && <RowPickerPopover task={task} actions={actions} anchor="inset-0" align="start" />}
          </td>
        );
      })}
      <td className={cn(tdClass, "pr-1 text-right")}>
        <div onClick={(e) => e.stopPropagation()} onDoubleClick={(e) => e.stopPropagation()} className={cn("inline-flex opacity-0 transition-opacity group-hover/tr:opacity-100 group-focus-within/tr:opacity-100", (menuOpen || selected) && "opacity-100")}>
          <DropdownMenu open={menuOpen} onOpenChange={setMenuOpen}>
            <DropdownMenuTrigger
              aria-label="More actions"
              className="inline-flex size-6 items-center justify-center rounded-md text-muted-foreground hover:bg-foreground/[0.06] hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none"
            >
              <EllipsisIcon className="size-4" />
            </DropdownMenuTrigger>
            <DropdownMenuContent align="end" className="w-60">
              <TaskMenuItems task={task} actions={actions} kind="dropdown" />
            </DropdownMenuContent>
          </DropdownMenu>
        </div>
      </td>
    </tr>
  );

  return (
    <ContextMenu>
      <ContextMenuTrigger asChild>{tr}</ContextMenuTrigger>
      <ContextMenuContent className="w-60">
        <TaskMenuItems task={task} actions={actions} kind="context" />
      </ContextMenuContent>
    </ContextMenu>
  );
});
