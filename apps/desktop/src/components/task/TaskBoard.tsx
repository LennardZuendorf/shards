/**
 * Kanban board (R6) over the shared view state: columns are grouping level 0 (section by default
 * in a project, status, priority, due, assignee, project or none), and the query and sort apply to
 * the cards. `board-model.ts` derives the columns and plans every drop; this component renders and
 * drags. Any column folds to a 48px strip (remembered per project and dimension); Cancelled starts
 * folded. A folded column still takes drops. While dragging, empty columns say "Move to <column>".
 */
import {
  closestCorners,
  DndContext,
  DragOverlay,
  KeyboardSensor,
  PointerSensor,
  useDroppable,
  useSensor,
  useSensors,
  type DragEndEvent,
  type DragOverEvent,
  type DragStartEvent,
} from "@dnd-kit/core";
import { SortableContext, useSortable, verticalListSortingStrategy } from "@dnd-kit/sortable";
import { CSS } from "@dnd-kit/utilities";
import { ChevronDownIcon, ChevronRightIcon, CircleDashedIcon, CircleDotIcon, CircleSlashIcon } from "lucide-react";
import { ShardsGlyph } from "@/components/shared/ShardsIcon";
import { useMemo, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { taskReopen, taskUpdate, type TaskUpdateArgs } from "@/lib/api";
import { toWire } from "@/lib/patch";
import { toastWithUndo } from "@/lib/query";
import type { PipelineContext } from "@/lib/task-pipeline";
import type { Task } from "@/lib/types";
import { cn } from "@/lib/utils";
import { usePatchMany, usePendingTakeBack, useTaskActions } from "./actions";
import { boardCollapseKey, buildBoard, isColumnCollapsed, planBoardDrop, runBoardDrop, type BoardColumn, type BoardInput } from "./board-model";
import { errorText } from "./patch";
import { useOpenIds, usePersistentSet } from "./hooks";
import { descendantCount, ORDER_STEP, openBlockers, type BoardStatus, type TaskNode } from "./model";
import { completeAnimated, KEYBOARD_DRAG, setKeyboardDrag } from "./selection";
import { TaskComposer } from "./TaskComposer";
import { useSignalSource } from "./signals";
import { TaskRow } from "./TaskRow";
import { useUnsaved } from "@/lib/unsaved";

export interface TaskBoardProps {
  /** The project the board belongs to; `null` on other lists, whose default columns are status. */
  project: string | null;
  /** Folded columns are remembered under this id off a project (`shards.board.<id>.<dimension>.collapsed`). */
  storageKey?: string;
  /** The view delivers manual order (Project and Inbox), so a section board's drag may write `order`. */
  reorderable?: boolean;
  /** The view's shared state: level 0 of `grouping` picks the columns; query and sort shape the cards. */
  state: BoardInput["state"];
  /** Grouping context (project titles, member names, now); open ids and `me` are added here. */
  ctx?: PipelineContext;
  tasks: Task[];
  completed: Task[];
  sections: string[];
  /** Section board only: create an (empty, per-viewer) section. */
  onAddSection?: (name: string) => void;
  /** Runs before a drop writes, so the column order is pinned first. */
  onBeforeDrop?: () => void;
}

type Column = BoardColumn & { icon?: ReactNode };

const flattenNodes = (nodes: readonly TaskNode[]): Task[] => nodes.flatMap((n) => [n.task, ...flattenNodes(n.children)]);

const STATUS_ICON: Record<BoardStatus, ReactNode> = {
  open: <CircleDashedIcon className="size-3.5 text-muted-foreground" />,
  progress: <CircleDotIcon className="size-3.5 text-status-working" />,
  blocked: <ShardsGlyph.blocked className="size-3.5 text-muted-foreground" />,
  done: <ShardsGlyph.done className="size-3.5 text-success" />,
  cancelled: <CircleSlashIcon className="size-3.5 text-muted-foreground" />,
};

export function TaskBoard({ project, storageKey, reorderable = false, state, ctx, tasks, completed, sections, onAddSection, onBeforeDrop }: TaskBoardProps) {
  const openIds = useOpenIds();
  const actions = useTaskActions();
  const patchMany = usePatchMany();
  const [, setPendingTakeBack] = usePendingTakeBack();
  const boardCtx = useMemo<PipelineContext>(() => ({ ...ctx, openIds, me: ctx?.me ?? actions.me, sections }), [ctx, openIds, actions.me, sections]);
  const model = useMemo(
    () => buildBoard({ project, reorderable, tasks, completed, sections, state, ctx: boardCtx }),
    [project, reorderable, tasks, completed, sections, state, boardCtx],
  );
  const dimension = model.dimension;
  const [toggled, toggleColumn] = usePersistentSet(boardCollapseKey(project ?? storageKey ?? "list", dimension));
  const columns: Column[] = useMemo(
    () => model.columns.map((c) => (dimension === "status" ? { ...c, icon: STATUS_ICON[c.key as BoardStatus] } : c)),
    [model.columns, dimension],
  );
  const isCollapsed = (key: string) => {
    const c = columns.find((x) => x.key === key);
    return c ? isColumnCollapsed(toggled, c) : false;
  };
  // Only the cards on screen count: not what a filter hides, not a folded column.
  const onScreen = useMemo(() => columns.filter((c) => !isColumnCollapsed(toggled, c)).flatMap((c) => flattenNodes(c.nodes)), [columns, toggled]);
  useSignalSource(onScreen);

  const nodeById = useMemo(() => {
    const m = new Map<string, TaskNode>();
    for (const c of columns) for (const n of c.nodes) m.set(n.task.id, n);
    return m;
  }, [columns]);
  const base = useMemo(() => Object.fromEntries(columns.map((c) => [c.key, c.nodes.map((n) => n.task.id)])), [columns]);
  const [drag, setDrag] = useState<{ active: string; from: string; containers: Record<string, string[]> } | null>(null);
  const containers = drag?.containers ?? base;
  const sensors = useSensors(useSensor(PointerSensor, { activationConstraint: { distance: 5 } }), useSensor(KeyboardSensor, KEYBOARD_DRAG));

  const find = (id: string, within: Record<string, string[]>) =>
    id.startsWith("col:") ? id.slice(4) : (Object.keys(within).find((k) => within[k].includes(id)) ?? null);

  const onDragStart = (e: DragStartEvent) => {
    setKeyboardDrag(e.activatorEvent instanceof KeyboardEvent);
    const id = String(e.active.id);
    const from = find(id, base);
    if (from !== null) setDrag({ active: id, from, containers: base });
  };

  const onDragOver = ({ active, over }: DragOverEvent) => {
    if (!drag || !over) return;
    const a = String(active.id);
    const o = String(over.id);
    const src = find(a, drag.containers);
    const dst = find(o, drag.containers);
    if (src === null || dst === null || src === dst) return;
    if (!columns.find((c) => c.key === dst)?.accepts) return;
    // A folded column renders no cards: keep the card where it is; the drop resolves on `col:`.
    if (isCollapsed(dst)) return;
    const target = drag.containers[dst];
    const idx = target.indexOf(o);
    const index = idx < 0 ? target.length : idx;
    setDrag({
      ...drag,
      containers: {
        ...drag.containers,
        [src]: drag.containers[src].filter((x) => x !== a),
        [dst]: [...target.slice(0, index), a, ...target.slice(index)],
      },
    });
  };

  const onDragEnd = ({ active, over }: DragEndEvent) => {
    setKeyboardDrag(false);
    const current = drag;
    setDrag(null);
    if (!current || !over) return;
    const a = String(active.id);
    const task = nodeById.get(a)?.task;
    const o = String(over.id);
    const overCol = find(o, current.containers);
    const dst = overCol !== null && isCollapsed(overCol) ? overCol : find(a, current.containers);
    if (!task || dst === null) return;
    const ids = [...(current.containers[dst] ?? [])];
    if (!ids.includes(a)) ids.push(a);
    if (!o.startsWith("col:") && ids.includes(o) && o !== a) {
      const from = ids.indexOf(a);
      const to = ids.indexOf(o);
      ids.splice(from, 1);
      ids.splice(to, 0, a);
    }
    const drop = planBoardDrop({ model, task, from: current.from, to: dst, ids, base, taskOf: (id) => nodeById.get(id)?.task, ctx: boardCtx });
    runBoardDrop(drop, task, {
      actions,
      completeAnimated,
      takeBack: setPendingTakeBack,
      reopen: taskReopen,
      patch: (items, onSuccess) => patchMany.mutate(items, onSuccess ? { onSuccess } : undefined),
      update: (t, args) => taskUpdate(t.id, toWire(args) as TaskUpdateArgs),
      beforeDrop: onBeforeDrop,
      info: (m) => toast.info(m),
      error: (e) => toast.error(errorText(e)),
      success: (m) => toast.success(m),
      undoToast: (m, undo) => toastWithUndo(m, undo),
    });
  };

  const activeNode = drag ? nodeById.get(drag.active) : null;

  return (
    <DndContext
      sensors={sensors}
      collisionDetection={closestCorners}
      onDragStart={onDragStart}
      onDragOver={onDragOver}
      onDragEnd={onDragEnd}
      onDragCancel={() => {
        setKeyboardDrag(false);
        setDrag(null);
      }}
    >
      {model.caption && <p className="mb-3 text-xs text-muted-foreground">{model.caption}</p>}
      <div className="-mx-(--task-gutter) flex min-h-[60vh] items-start gap-4 overflow-x-auto px-(--task-gutter) pt-1 pb-10">
        {columns.map((c) => (
          <BoardColumnView
            key={c.key}
            column={c}
            ids={containers[c.key] ?? []}
            nodeById={nodeById}
            openIds={openIds}
            highlight={!!drag && drag.from !== c.key && (containers[c.key] ?? []).includes(drag.active)}
            dragging={!!drag}
            collapsed={isCollapsed(c.key)}
            onToggle={() => toggleColumn(c.key)}
          />
        ))}
        {dimension === "section" && onAddSection && <AddSectionColumn existing={columns.map((c) => c.key)} onAdd={onAddSection} />}
      </div>
      {createPortal(
        <DragOverlay dropAnimation={{ duration: 160, easing: "cubic-bezier(0.2, 0, 0, 1)" }}>
          {activeNode ? (
            <div className="w-[288px] cursor-grabbing">
              <TaskRow task={activeNode.task} variant="card" subtaskCount={descendantCount(activeNode)} drag={{ isOverlay: true }} />
            </div>
          ) : null}
        </DragOverlay>,
        document.body,
      )}
    </DndContext>
  );
}

function BoardColumnView({
  column,
  ids,
  nodeById,
  openIds,
  highlight,
  dragging,
  collapsed,
  onToggle,
}: {
  column: Column;
  ids: string[];
  nodeById: Map<string, TaskNode>;
  openIds: ReadonlySet<string>;
  highlight: boolean;
  dragging: boolean;
  collapsed: boolean;
  onToggle: () => void;
}) {
  const { setNodeRef, isOver } = useDroppable({ id: `col:${column.key}`, disabled: !column.accepts });
  const [adding, setAdding] = useState(false);
  const last = ids.length ? (nodeById.get(ids[ids.length - 1])?.task.order ?? null) : null;
  if (collapsed) {
    return (
      <section
        ref={setNodeRef}
        aria-label={`${column.title} (collapsed)`}
        data-board-column={column.key}
        data-collapsed=""
        className={cn(
          "flex max-h-[calc(100svh-11rem)] min-h-48 w-12 shrink-0 flex-col items-center rounded-(--radius-sheet) transition-colors",
          isOver && column.accepts && "bg-accent ring-1 ring-ring",
          dragging && !column.accepts && "opacity-60",
        )}
      >
        <button
          type="button"
          onClick={onToggle}
          aria-expanded={false}
          aria-label={`Expand ${column.title}`}
          className="flex w-full flex-1 flex-col items-center gap-2 rounded-xl px-1 py-2.5 text-muted-foreground transition-colors hover:bg-foreground/[0.04] hover:text-foreground"
        >
          <ChevronRightIcon className="size-3.5 shrink-0" />
          {column.icon}
          <span className="text-[13px] font-semibold whitespace-nowrap text-foreground [writing-mode:vertical-rl] rotate-180">{column.title}</span>
          <span className="text-xs tabular-nums">{ids.length}</span>
        </button>
      </section>
    );
  }
  return (
    <section
      ref={setNodeRef}
      aria-label={column.title}
      data-board-column={column.key}
      className={cn(
        "flex max-h-[calc(100svh-11rem)] w-[312px] shrink-0 flex-col rounded-(--radius-sheet) transition-colors",
        (highlight || isOver) && column.accepts && "bg-accent ring-1 ring-ring",
        dragging && !column.accepts && "opacity-60",
      )}
    >
      <header className="group/ch flex h-10 shrink-0 items-center gap-2 px-1">
        <button
          type="button"
          onClick={onToggle}
          aria-expanded
          aria-label={`Collapse ${column.title}`}
          className="-ml-1 inline-flex size-5 items-center justify-center rounded text-muted-foreground/70 hover:bg-foreground/[0.06] hover:text-foreground"
        >
          <ChevronDownIcon className="size-3.5" />
        </button>
        {column.icon}
        <h2 className="truncate text-[13px] font-normal text-muted-foreground">{column.title}</h2>
        <span className="text-xs text-muted-foreground tabular-nums">{ids.length}</span>
        {column.addDefaults && (
          <Button variant="ghost" size="icon-xs" className="ml-auto text-muted-foreground" aria-label={`Add task to ${column.title}`} onClick={() => setAdding(true)}>
            <ShardsGlyph.add />
          </Button>
        )}
      </header>
      <div className="flex min-h-12 flex-1 flex-col gap-2 overflow-y-auto pt-0.5 pb-3.5">
        <div role={ids.length > 0 ? "list" : undefined} aria-label={ids.length > 0 ? `${column.title} tasks` : undefined} className="flex flex-col gap-2">
        <SortableContext id={column.key} items={ids} strategy={verticalListSortingStrategy}>
          {ids.map((id) => {
            const node = nodeById.get(id);
            return node ? <Card key={id} node={node} blocked={openBlockers(node.task, openIds).length} /> : null;
          })}
        </SortableContext>
        </div>
        {ids.length === 0 && !adding && (
          <div
            className={cn(
              "flex h-16 items-center justify-center rounded-xl px-2 text-center text-[13px] text-muted-foreground",
              dragging && column.accepts ? "border border-dashed border-foreground/25" : "border border-dashed border-border",
            )}
          >
            {column.accepts && dragging ? `Move to ${column.title}` : column.emptyText}
          </div>
        )}
        {column.addDefaults && (
          <TaskComposer
            key={adding ? "open" : "closed"}
            autoOpen={adding}
            onClose={() => setAdding(false)}
            compact
            className="px-1"
            defaults={{ ...column.addDefaults, order: (last ?? 0) + ORDER_STEP }}
          />
        )}
      </div>
    </section>
  );
}

function Card({ node, blocked }: { node: TaskNode; blocked: number }) {
  const { attributes, listeners, setNodeRef, transform, transition, isDragging } = useSortable({ id: node.task.id });
  return (
    <div ref={setNodeRef} style={{ transform: CSS.Translate.toString(transform), transition }}>
      <TaskRow
        task={node.task}
        variant="card"
        subtaskCount={descendantCount(node)}
        blockedCount={blocked}
        drag={{ attributes, listeners: listeners as never, isDragging }}
      />
    </div>
  );
}

/** Ghost column at the end of a section board: click, name, Enter. */
function AddSectionColumn({ existing, onAdd }: { existing: string[]; onAdd: (name: string) => void }) {
  const [editing, setEditing] = useState(false);
  const [name, setName] = useState("");
  const submit = () => {
    const n = name.trim();
    if (!n) return setEditing(false);
    if (existing.includes(n)) {
      toast.error(`A section “${n}” already exists`);
      return;
    }
    onAdd(n);
    setName("");
    setEditing(false);
  };
  useUnsaved("new-section", editing && name.trim() !== "");
  if (!editing) {
    return (
      <button
        type="button"
        onClick={() => setEditing(true)}
        className="flex h-12 w-[272px] shrink-0 items-center gap-2 rounded-(--radius-sheet) border border-dashed border-border px-4 text-[13px] font-medium text-muted-foreground transition-colors hover:border-ring hover:text-foreground"
      >
        <ShardsGlyph.add className="size-4" /> Add section
      </button>
    );
  }
  return (
    <div className="w-[272px] shrink-0 rounded-xl bg-muted/40 p-2">
      <input
        autoFocus
        value={name}
        onChange={(e) => setName(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "Enter") submit();
          if (e.key === "Escape") {
            e.stopPropagation();
            setEditing(false);
          }
        }}
        onBlur={submit}
        placeholder="Name this section"
        aria-label="Section name"
        className="h-8 w-full rounded-md border bg-background px-2.5 text-[13px] font-semibold outline-none focus-visible:ring-2 focus-visible:ring-ring"
      />
    </div>
  );
}
