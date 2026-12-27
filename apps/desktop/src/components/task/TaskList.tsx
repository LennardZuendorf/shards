/**
 * Grouped task list, drawn from the engine's model (`useTaskViewModel`, ttv/10): collapsible group headers, subtasks nested under parents (collapsible),
 * an inline "Add task" row per group, and drag & drop (dnd-kit) that reorders within a group
 * (writing `order` midpoints) and moves between groups (each group says what a drop means,
 * e.g. `{section}` in a project or `{due}` in Upcoming).
 */
import {
  closestCenter,
  DndContext,
  DragOverlay,
  KeyboardSensor,
  MeasuringStrategy,
  PointerSensor,
  pointerWithin,
  useDroppable,
  useSensor,
  useSensors,
  type CollisionDetection,
  type DragEndEvent,
  type DragOverEvent,
  type DragStartEvent,
} from "@dnd-kit/core";
import { SortableContext, useSortable, verticalListSortingStrategy } from "@dnd-kit/sortable";
import { CSS } from "@dnd-kit/utilities";
import { Fragment, useCallback, useEffect, useId, useMemo, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { useVirtualRows, VIRTUAL_THRESHOLD } from "@/components/shared/virtual-rows";
import { taskUpdate, type TaskUpdateArgs } from "@/lib/api";
import { toWire, undoFor } from "@/lib/patch";
import { toastWithUndo } from "@/lib/query";
import { toast } from "sonner";
import type { Task } from "@/lib/types";
import { cn } from "@/lib/utils";
import type { TaskFilters } from "@/lib/ui-contract";
import { filtersActive } from "@/lib/view-options";
import { usePatchMany } from "./actions";
import { isGroupCollapsed, type GroupDef } from "./group-def";
import { FilteredToZero } from "./FilterChips";
import { GroupHeader } from "./GroupHeader";
import { frameClass, headerTier, type GroupHeaderTier } from "./group-tier";
import type { DropPlan } from "@/lib/task-dimensions";
import type { GroupNode } from "@/lib/task-pipeline";
import { useOpenIds, useOpenTaskMap } from "./hooks";
import { countTopLevel, descendantCount, ORDER_STEP, openBlockers, planReorder, statusDrop, type TaskNode } from "./model";
import {
  clearVisibleOrder,
  KEYBOARD_DRAG,
  registerPlaces,
  registerTasks,
  setKeyboardDrag,
  setVisibleOrder,
  unregisterTasks,
  useCursorRows,
  type RowPlace,
} from "./selection";
import { TaskComposer } from "./TaskComposer";
import { useSignalSource } from "./signals";
import { TaskRow, type TaskRowProps } from "./TaskRow";
import { useTaskViewModel, type TaskViewModel } from "./useTaskTable";

/** Renderer-only half of a group: nodes the pure `GroupDef` cannot carry. */
export interface GroupDecor {
  /** Header; a string for data-driven groups, JSX where a view adds chrome. */
  title?: ReactNode;
  /** Right side of the header (menus, "Reschedule"). */
  actions?: ReactNode;
  /** Shown under the header when the group has no tasks. */
  empty?: ReactNode;
}

export type TaskGroupSpec = Omit<GroupDef, "title"> & GroupDecor;

export interface TaskListProps {
  /** The view's delivered groups; without `model` the list runs them through the engine at its defaults. */
  groups: TaskGroupSpec[];
  /** The engine's model of this list (`useTaskViewModel`); the list renders it as given. */
  model?: TaskViewModel<TaskGroupSpec>;
  /** localStorage key prefix for collapsed groups/parents. */
  storageKey: string;
  rowProps?: Pick<TaskRowProps, "showDue" | "showCompleted" | "renderTitle" | "density">;
  /** Disable drag & drop entirely (search results). */
  static?: boolean;
  /** Runs right before a drop writes its patch (sectioned lists pin their section order). */
  onBeforeDrop?: () => void;
  /** A Display sort is on: reorder shortcuts explain that manual order is off. Defaults to the model's. */
  sorted?: boolean;
  /** Active filters and how to clear them: when they leave no row, the R28 filtered-to-zero state shows. */
  filters?: { value: TaskFilters; onChange: (f: TaskFilters) => void };
  className?: string;
}

const GROUP_PREFIX = "group:";

/** Shown when a drop would change a task's status: the board owns those actions (claim, release, take back). */
export const STATUS_DROP_MESSAGE = "Use the board to change status";

interface Built {
  spec: TaskGroupSpec;
  roots: TaskNode[];
  node: GroupNode<TaskGroupSpec>;
}

const PATH_SEPARATOR = " › ";

/** What a leaf's merged drop writes: a patch, or a status level that needs no status change; `null` refuses. */
function dropWrites(plan: DropPlan, task: Task): TaskUpdateArgs | null {
  if (plan?.kind === "patch") return plan.args;
  if (plan?.kind === "status" && statusDrop(task, plan.to) === null) return plan.args ?? {};
  return null;
}

/** A leaf group of the engine as the spec the list draws (the delivered spec where there is one). */
function shownSpec(n: GroupNode<TaskGroupSpec>): TaskGroupSpec {
  if (n.def) return n.def.tasks === n.tasks && !!n.def.reorder === n.reorder ? n.def : { ...n.def, tasks: n.tasks, reorder: n.reorder };
  const drop = n.drop;
  return {
    key: n.key,
    title: n.title,
    label: n.label,
    tasks: n.tasks,
    reorder: n.reorder,
    dropZoneOnly: n.dropZoneOnly,
    dropArgs: drop ? (t: Task) => dropWrites(drop(t), t) : undefined,
  };
}

export function TaskList(props: TaskListProps) {
  return props.model ? <TaskListBody {...props} model={props.model} /> : <DerivedTaskList {...props} />;
}

/** No model given: the delivered groups through the same engine with the default state. */
function DerivedTaskList(props: TaskListProps) {
  const model = useTaskViewModel<TaskGroupSpec>({ delivered: props.groups, storageKey: props.storageKey });
  return <TaskListBody {...props} model={model} />;
}

function TaskListBody({ model, rowProps, static: staticProp, className, onBeforeDrop, sorted: sortedProp, filters }: TaskListProps & { model: TaskViewModel<TaskGroupSpec> }) {
  const { pipeline, collapsed, toggleGroup, toggleParent } = model;
  const collapsedGroups = collapsed.groups;
  const collapsedParents = collapsed.parents;
  const isStatic = !!staticProp || pipeline.copies;
  const openIds = useOpenIds();
  const openMap = useOpenTaskMap();
  const patchMany = usePatchMany();

  const built: Built[] = useMemo(() => pipeline.leaves.map((n) => ({ spec: shownSpec(n), roots: n.roots, node: n })), [pipeline.leaves]);
  const nested = useMemo(() => pipeline.leaves.some((n) => n.depth > 0), [pipeline.leaves]);
  // Every titled group's name, the whole path for a nested one ("Shards launch › Overdue").
  const names = useMemo(() => {
    const out = new Map<string, { name: string; titled: boolean; plain: boolean }>();
    const walk = (ns: readonly GroupNode<TaskGroupSpec>[], trail: readonly string[]) => {
      for (const n of ns) {
        const title = n.def ? n.def.title : n.title;
        const own = typeof title === "string" ? title : title ? (n.def?.label ?? n.label ?? "section") : "";
        const path = own ? [...trail, own] : trail;
        out.set(n.key, { name: path.join(PATH_SEPARATOR), titled: !!title, plain: typeof title === "string" });
        walk(n.children, path);
      }
    };
    walk(pipeline.groups, []);
    return out;
  }, [pipeline.groups]);
  const nodeById = useMemo(() => {
    const m = new Map<string, TaskNode>();
    const walk = (ns: TaskNode[]) =>
      ns.forEach((n) => {
        m.set(n.task.id, n);
        walk(n.children);
      });
    built.forEach((b) => walk(b.roots));
    return m;
  }, [built]);
  // A label level repeats a task across groups: each group draws its own node.
  const rootsByGroup = useMemo(() => new Map(built.map((b) => [b.spec.key, new Map(b.roots.map((n) => [n.task.id, n]))])), [built]);
  const base = useMemo(
    () => (pipeline.copies ? Object.fromEntries(built.map((b) => [b.spec.key, b.roots.map((n) => n.task.id)])) : pipeline.containers),
    [pipeline.copies, pipeline.containers, built],
  );

  const [drag, setDrag] = useState<{ active: string; from: string; containers: Record<string, string[]> } | null>(null);
  const containers = drag?.containers ?? base;

  const sensors = useSensors(useSensor(PointerSensor, { activationConstraint: { distance: 5 } }), useSensor(KeyboardSensor, KEYBOARD_DRAG));

  // Every shown row's place, for the keyboard structure edits in TaskView (⌘⇧↑/↓, Tab, ⇧Tab).
  useEffect(() => {
    const entries: [string, RowPlace][] = pipeline.places.map(([id, p]) => [
      id,
      { siblings: p.siblings, manual: p.manual && !isStatic, sorted: sortedProp ?? p.sorted, parent: p.parent, children: p.children, beforeWrite: onBeforeDrop },
    ]);
    return registerPlaces(entries);
  }, [pipeline.places, isStatic, onBeforeDrop, sortedProp]);

  // The selection store's explicit source: shown rows in render order and every task this list holds.
  const source = useId();
  // Only rows on screen carry the view's signal: a folded group or parent hides its own.
  const onScreen = useMemo(() => pipeline.rows.flatMap((r) => (r.kind === "task" ? [r.task] : [])), [pipeline.rows]);
  useSignalSource(onScreen);
  const windowed = onScreen.length > VIRTUAL_THRESHOLD;
  // A label level draws a task in several groups: only its first shown row may take the accent.
  const firstShown = useMemo(() => {
    const first = new Map<string, string>();
    for (const r of pipeline.rows) if (r.kind === "task" && !first.has(r.taskId)) first.set(r.taskId, r.groupPath.at(-1) ?? "");
    return first;
  }, [pipeline.rows]);
  useEffect(() => {
    registerTasks(source, [...nodeById.values()].map((n) => n.task));
    return () => unregisterTasks(source);
  }, [source, nodeById]);
  useEffect(() => {
    const ids: string[] = [];
    for (const r of pipeline.rows) if (r.kind === "task") ids.push(r.taskId);
    setVisibleOrder(source, ids);
    return () => clearVisibleOrder(source);
  }, [source, pipeline.rows]);
  const findContainer = useCallback(
    (id: string, within: Record<string, string[]>) => {
      if (id.startsWith(GROUP_PREFIX)) return id.slice(GROUP_PREFIX.length);
      return Object.keys(within).find((k) => within[k].includes(id)) ?? null;
    },
    [],
  );
  const specOf = useCallback((key: string) => built.find((b) => b.spec.key === key)?.spec ?? null, [built]);

  const collision: CollisionDetection = useCallback((args) => {
    const hits = pointerWithin(args);
    const taskHit = hits.find((h) => !String(h.id).startsWith(GROUP_PREFIX));
    if (taskHit) return [taskHit];
    if (hits.length) {
      // inside a group but between rows: closest row of that group, else the group itself
      const inner = closestCenter({
        ...args,
        droppableContainers: args.droppableContainers.filter((c) => !String(c.id).startsWith(GROUP_PREFIX)),
      });
      return inner.length ? [inner[0], ...hits] : hits;
    }
    return closestCenter(args);
  }, []);

  const onDragStart = (e: DragStartEvent) => {
    setKeyboardDrag(e.activatorEvent instanceof KeyboardEvent);
    const id = String(e.active.id);
    const from = findContainer(id, base);
    if (from) setDrag({ active: id, from, containers: base });
  };

  const onDragOver = ({ active, over }: DragOverEvent) => {
    if (!drag || !over) return;
    const activeId = String(active.id);
    const overId = String(over.id);
    const src = findContainer(activeId, drag.containers);
    const dst = findContainer(overId, drag.containers);
    if (!src || !dst || src === dst) return;
    const dspec = specOf(dst);
    if (!dspec) return;
    const task = nodeById.get(activeId)?.task;
    if (dst !== drag.from && (!task || !dspec.dropArgs || dspec.dropArgs(task) === null)) return;
    const target = drag.containers[dst];
    const overIndex = target.indexOf(overId);
    const below =
      over.rect && active.rect.current.translated ? active.rect.current.translated.top > over.rect.top + over.rect.height / 2 : false;
    const index = overIndex < 0 ? target.length : overIndex + (below ? 1 : 0);
    setDrag({
      ...drag,
      containers: {
        ...drag.containers,
        [src]: drag.containers[src].filter((x) => x !== activeId),
        [dst]: [...target.slice(0, index), activeId, ...target.slice(index)],
      },
    });
  };

  const onDragEnd = ({ active, over }: DragEndEvent) => {
    setKeyboardDrag(false);
    const state = drag;
    setDrag(null);
    if (!state || !over) return;
    const activeId = String(active.id);
    const task = nodeById.get(activeId)?.task;
    if (!task) return;
    const overContainer = findContainer(String(over.id), base);
    if (overContainer && overContainer !== state.from) {
      const plan = built.find((b) => b.spec.key === overContainer)?.node.drop?.(task);
      if (plan?.kind === "status" && statusDrop(task, plan.to) !== null) {
        toast.info(STATUS_DROP_MESSAGE);
        return;
      }
    }
    const dst = findContainer(activeId, state.containers);
    if (!dst) return;
    const ids = [...state.containers[dst]];
    // final position within the destination
    const overId = String(over.id);
    if (!overId.startsWith(GROUP_PREFIX) && ids.includes(overId) && overId !== activeId) {
      const from = ids.indexOf(activeId);
      const to = ids.indexOf(overId);
      ids.splice(from, 1);
      ids.splice(to, 0, activeId);
    }
    const spec = specOf(dst);
    if (!spec) return;
    const moved = dst !== state.from;
    if (moved && (!spec.dropArgs || spec.dropArgs(task) === null)) return;
    const index = ids.indexOf(activeId);
    if (!moved && base[dst].indexOf(activeId) === index) return;

    const writes = new Map<string, TaskUpdateArgs>();
    const dropArgs = moved ? (spec.dropArgs?.(task) ?? {}) : {};
    if (moved) writes.set(activeId, { ...dropArgs });
    if (spec.reorder) {
      const group = ids.filter((x) => x !== activeId).map((x) => ({ id: x, order: nodeById.get(x)?.task.order ?? null }));
      for (const w of planReorder(group, activeId, index)) {
        writes.set(w.id, { ...(writes.get(w.id) ?? {}), order: w.order });
      }
    }
    const items = [...writes.entries()]
      .map(([id, args]) => ({ task: nodeById.get(id)?.task as Task, args }))
      .filter((x) => x.task && Object.keys(x.args).length);
    if (items.length) {
      onBeforeDrop?.();
      // A move between groups writes that group's field: one Undo restores it.
      const name = built.find((b) => b.spec.key === dst)?.node.depth ? (names.get(dst)?.name ?? null) : (spec.label ?? (typeof spec.title === "string" ? spec.title : null));
      const undo = moved && Object.keys(dropArgs).length ? undoFor(task, dropArgs) : null;
      patchMany.mutate(items, {
        onSuccess: () => {
          if (!moved || !Object.keys(dropArgs).length) return;
          const text = name ? `Moved to ${name}` : "Moved";
          // An empty inverse (an owner the core cannot clear) gets a plain toast, never a dead Undo.
          if (undo) toastWithUndo(text, () => taskUpdate(task.id, toWire(undo) as TaskUpdateArgs));
          else toast.success(text);
        },
      });
    }
  };

  const activeNode = drag ? nodeById.get(drag.active) : null;
  if (filters && filtersActive(filters.value) && !built.some((b) => b.spec.tasks.length > 0)) {
    return <FilteredToZero filters={filters.value} onChange={filters.onChange} />;
  }

  const renderNode = (n: GroupNode<TaskGroupSpec>): ReactNode => {
    const label = names.get(n.key);
    const tier = headerTier(n.depth, nested);
    const def = n.def;
    const common = {
      groupKey: n.key,
      tier,
      name: label?.name || "section",
      ariaLabel: label?.plain ? label.name : undefined,
      title: def ? def.title : n.title,
      titled: !!label?.titled,
      collapsible: n.collapsible,
      collapsed: isGroupCollapsed(n, collapsedGroups),
      onToggle: () => toggleGroup(n.key),
      dim: def?.dim,
      actions: def?.actions,
    };
    if (!n.leaf) {
      // A group of groups: its header, then the levels under it.
      if (n.dropZoneOnly && n.tasks.length === 0 && !drag) return null;
      return (
        <Group key={n.key} {...common} count={n.count} droppable={false} highlight={false}>
          {!common.collapsed && (
            <>
              {n.children.map(renderNode)}
              {def?.addDefaults && <TaskComposer defaults={def.addDefaults} label={def.addLabel} />}
            </>
          )}
        </Group>
      );
    }
    const spec = shownSpec(n);
    const ids = containers[spec.key] ?? [];
    // Empty custom groups exist only as drop targets while a row is being dragged.
    if (spec.dropZoneOnly && ids.length === 0 && !drag) return null;
    const lastOrder = (() => {
      let max: number | null = null;
      for (const t of spec.tasks) if (typeof t.order === "number" && (max === null || t.order > max)) max = t.order;
      return max;
    })();
    const addDefaults = spec.addDefaults ? { ...spec.addDefaults, order: spec.reorder ? (lastOrder ?? 0) + ORDER_STEP : spec.addDefaults.order } : null;
    return (
      <Group
        key={spec.key}
        {...common}
        title={spec.title}
        count={countTopLevel(spec.tasks)}
        droppable={!isStatic}
        highlight={!!drag && drag.from !== spec.key && ids.includes(drag.active)}
      >
        {!common.collapsed && (
          <>
            {ids.length > 0 && (
              <div role="list" className={common.titled && tier === "flat" ? "pt-1" : undefined}>
                <SortableContext id={spec.key} items={ids} strategy={verticalListSortingStrategy} disabled={isStatic}>
                  <WindowedNodes
                    ids={ids}
                    enabled={windowed}
                    active={drag?.active ?? null}
                    nodeOf={(id) => rootsByGroup.get(spec.key)?.get(id) ?? nodeById.get(id)}
                    render={(node) => (
                      <SortableNode
                        node={node}
                        disabled={!!isStatic}
                        collapsedParents={collapsedParents}
                        toggleParent={toggleParent}
                        openIds={openIds}
                        parentTitle={(n) => (n.orphanOf ? (openMap.get(n.orphanOf)?.title ?? n.orphanOf) : null)}
                        rowProps={rowProps}
                        copy={(id) => pipeline.copies && firstShown.get(id) !== spec.key}
                      />
                    )}
                  />
                </SortableContext>
              </div>
            )}
            {ids.length === 0 &&
              (drag && spec.dropZoneOnly ? (
                <div className="my-1.5 flex h-10 items-center justify-center rounded-lg border border-dashed border-foreground/25 text-xs text-muted-foreground">
                  Move to {n.depth > 0 ? (label?.name ?? "this group") : (spec.label ?? (typeof spec.title === "string" ? spec.title : "this group"))}
                </div>
              ) : (
                spec.empty
              ))}
            {addDefaults && <TaskComposer defaults={addDefaults} label={spec.addLabel} />}
          </>
        )}
      </Group>
    );
  };

  const content = <div className={cn("pb-10", className)}>{pipeline.groups.map(renderNode)}</div>;

  if (isStatic) return content;
  return (
    <DndContext
      sensors={sensors}
      collisionDetection={collision}
      measuring={{ droppable: { strategy: MeasuringStrategy.Always } }}
      onDragStart={onDragStart}
      onDragOver={onDragOver}
      onDragEnd={onDragEnd}
      onDragCancel={() => {
        setKeyboardDrag(false);
        setDrag(null);
      }}
    >
      {content}
      {createPortal(
        <DragOverlay dropAnimation={{ duration: 160, easing: "cubic-bezier(0.2, 0, 0, 1)" }}>
          {activeNode ? (
            <div className="cursor-grabbing">
              <TaskRow
                task={activeNode.task}
                subtaskCount={descendantCount(activeNode)}
                blockedCount={openBlockers(activeNode.task, openIds).length}
                drag={{ isOverlay: true }}
                {...rowProps}
              />
            </div>
          ) : null}
        </DragOverlay>,
        document.body,
      )}
    </DndContext>
  );
}

/* ---------------------------------------------------------------- group */

function Group({
  groupKey,
  tier,
  name,
  ariaLabel,
  title,
  titled,
  count,
  collapsible,
  collapsed,
  onToggle,
  dim,
  actions,
  droppable,
  highlight,
  children,
}: {
  groupKey: string;
  tier: GroupHeaderTier;
  name: string;
  ariaLabel?: string;
  title: ReactNode;
  titled: boolean;
  count: number;
  collapsible: boolean;
  collapsed: boolean;
  onToggle: () => void;
  dim?: boolean;
  actions?: ReactNode;
  droppable: boolean;
  highlight: boolean;
  children: ReactNode;
}) {
  const { setNodeRef, isOver } = useDroppable({ id: `${GROUP_PREFIX}${groupKey}`, disabled: !droppable });
  return (
    <section
      ref={setNodeRef}
      role="group"
      aria-label={ariaLabel}
      className={cn("relative rounded-lg transition-colors", frameClass(tier, titled), (highlight || isOver) && droppable && "bg-accent")}
    >
      {titled && (
        <GroupHeader tier={tier} title={title} name={name} count={count} collapsible={collapsible} collapsed={collapsed} onToggle={onToggle} dim={dim} actions={actions} />
      )}
      {children}
    </section>
  );
}

/* --------------------------------------------------------------- nodes */

/** A group's top-level rows (each with its subtasks), windowed when the list is long. */
function WindowedNodes({
  ids,
  enabled,
  active,
  nodeOf,
  render,
}: {
  ids: readonly string[];
  enabled: boolean;
  /** The row being dragged stays mounted while the list scrolls under it. */
  active: string | null;
  nodeOf: (id: string) => TaskNode | undefined;
  render: (node: TaskNode) => ReactNode;
}) {
  // A subtask keeps its whole top-level row mounted.
  const indexOf = new Map<string, number>();
  if (enabled) {
    const add = (node: TaskNode, index: number) => {
      indexOf.set(node.task.id, index);
      node.children.forEach((child) => add(child, index));
    };
    ids.forEach((id, index) => {
      const node = nodeOf(id);
      if (node) add(node, index);
    });
  }
  const cursor = useCursorRows(indexOf);
  const dragged = active ? indexOf.get(active) : undefined;
  const { setAnchor, rows, tail, measure } = useVirtualRows({
    count: ids.length,
    enabled,
    estimate: ESTIMATED_ROW,
    getKey: (i) => ids[i] ?? String(i),
    scroller: (anchor) => anchor.closest<HTMLElement>("#main"),
    keep: () => (dragged === undefined ? cursor : [...cursor, dragged]),
  });
  const node = (index: number) => {
    const found = nodeOf(ids[index] ?? "");
    return found ? render(found) : null;
  };
  // One shape whether windowed or not, so crossing the threshold remounts no row (and keeps focus).
  return (
    <div ref={setAnchor}>
      {rows.map(({ index, gap }) => (
        <Fragment key={ids[index]}>
          {gap > 0 && <div aria-hidden="true" style={{ height: gap }} />}
          <div ref={measure} data-index={index}>
            {node(index)}
          </div>
        </Fragment>
      ))}
      {tail > 0 && <div aria-hidden="true" style={{ height: tail }} />}
    </div>
  );
}

/** A comfortable row and its gap; measured once mounted. */
const ESTIMATED_ROW = 48;

function SortableNode({
  node,
  disabled,
  collapsedParents,
  toggleParent,
  openIds,
  parentTitle,
  rowProps,
  copy,
}: {
  node: TaskNode;
  disabled: boolean;
  collapsedParents: ReadonlySet<string>;
  toggleParent: (id: string) => void;
  openIds: ReadonlySet<string>;
  parentTitle: (n: TaskNode) => string | null;
  rowProps?: TaskListProps["rowProps"];
  /** A row that repeats one drawn above. */
  copy: (id: string) => boolean;
}) {
  const { attributes, listeners, setNodeRef, transform, transition, isDragging } = useSortable({ id: node.task.id, disabled });
  const style = { transform: CSS.Translate.toString(transform), transition };
  return (
    <div ref={setNodeRef} style={style} className={cn(isDragging && "relative z-10")}>
      <NodeRows
        node={node}
        depth={0}
        drag={disabled ? undefined : { attributes, listeners: listeners as never, isDragging }}
        collapsedParents={collapsedParents}
        toggleParent={toggleParent}
        openIds={openIds}
        parentTitle={parentTitle}
        rowProps={rowProps}
        copy={copy}
      />
    </div>
  );
}

function NodeRows({
  node,
  depth,
  drag,
  collapsedParents,
  toggleParent,
  openIds,
  parentTitle,
  rowProps,
  copy,
}: {
  node: TaskNode;
  depth: number;
  drag?: TaskRowProps["drag"];
  collapsedParents: ReadonlySet<string>;
  toggleParent: (id: string) => void;
  openIds: ReadonlySet<string>;
  parentTitle: (n: TaskNode) => string | null;
  rowProps?: TaskListProps["rowProps"];
  copy: (id: string) => boolean;
}) {
  const collapsed = collapsedParents.has(node.task.id);
  const count = descendantCount(node);
  return (
    <Fragment>
      <div className="pb-1">
        <TaskRow
          task={node.task}
          depth={depth}
          subtaskCount={count}
          collapsed={collapsed}
          onToggleCollapse={count ? () => toggleParent(node.task.id) : undefined}
          parentTitle={depth === 0 ? parentTitle(node) : null}
          blockedCount={openBlockers(node.task, openIds).length}
          drag={drag}
          quiet={copy(node.task.id)}
          {...rowProps}
        />
      </div>
      {!collapsed && !drag?.isDragging &&
        node.children.map((c) => (
          <NodeRows
            key={c.task.id}
            node={c}
            depth={depth + 1}
            collapsedParents={collapsedParents}
            toggleParent={toggleParent}
            openIds={openIds}
            parentTitle={parentTitle}
            rowProps={rowProps}
            copy={copy}
          />
        ))}
    </Fragment>
  );
}
