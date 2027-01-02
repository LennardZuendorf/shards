import { CheckIcon, CopyIcon, FolderPlusIcon, InboxIcon, KeyboardIcon, MessageSquareIcon, MonitorIcon, MoonIcon, PanelLeftIcon, RotateCcwIcon, SlidersHorizontalIcon, SunIcon, Trash2Icon } from "lucide-react";
import { ShardsGlyph } from "@/components/shared/ShardsIcon";
import { useMemo, useState, type ReactElement } from "react";
import { defaultFilter } from "cmdk";
import { MemberAvatar } from "@/components/shared/Avatar";
import { ProjectDot } from "@/components/shared/ProjectDot";
import { useAllMemories } from "@/components/memory/hooks";
import { useHandoffLabel, useOpenHandoff } from "@/components/agent/handoff-context";
import { useTaskActions } from "@/components/task/actions";
import { quickDates } from "@/components/task/pickers";
import { completeAnimated, rowTask, selectNeighbourOf, useSelectedId, visibleRowIds } from "@/components/task/selection";
import { DueChip } from "@/components/shared/DueChip";
import { Kbd } from "@/components/shared/Kbd";
import { PriorityFlag } from "@/components/shared/PriorityFlag";
import { Command, CommandDialog, CommandEmpty, CommandGroup, CommandInput, CommandItem, CommandList, CommandSeparator, CommandShortcut } from "@/components/ui/command";
import { useSidebar } from "@/components/ui/sidebar";
import { openManageViews, openNewView } from "@/components/views/dialog-store";
import { moveDueToDay } from "@/lib/dates";
import { handoffContext } from "@/lib/handoff-context";
import { useLabels, useMemberMap, useNoteFiles, useProjectCounts, useProjects, useTask, useTasks } from "@/lib/hooks";
import { navigate, paths } from "@/lib/router";
import { useSavedViews } from "@/lib/saved-views";
import { PRIORITIES, type Task } from "@/lib/types";
import { closeDetail, openTask, useDetail } from "./detail";
import { focusModeStore } from "./focus-mode";
import { PALETTE_ROUTES } from "./nav-lists";
import { PALETTE_CLI, ROUTE_CLI } from "./palette-cli";
import { openQuickAdd } from "./quickadd-store";
import { openAddProject } from "./project-dialog-store";
import { ROUTES } from "./routes";
import { useThemeCycle } from "./theme";
import { openShortcuts, paletteStore } from "./ui-store";

const NAV = PALETTE_ROUTES;

const ITEM = "gap-2.5 [&>svg:last-child]:hidden";

/** Hand-off results rank first and task actions last, so a typed destination plus Enter never edits the selected task. */
const weight = (value: string) => (value.startsWith("handoff:") ? 1 : value.startsWith("task-action:") ? 0.25 : 0.5);

/** The CLI equivalent of a command, right-aligned in mono. */
function Cli({ cmd }: { cmd: string }) {
  return (
    <CommandShortcut data-cli="" className="font-mono tracking-normal">
      {cmd}
    </CommandShortcut>
  );
}

/** The rows whose fields hold every word of the search, capped for the list. */
function hits<T>(rows: T[] | undefined, needle: string, fields: (row: T) => string[]): T[] {
  if (!needle) return [];
  const words = needle.split(/\s+/);
  return (rows ?? []).filter((row) => words.every((w) => fields(row).some((f) => f.toLowerCase().includes(w)))).slice(0, 40);
}

/** ⌘K: navigate, create, toggle theme, jump to a task by title. */
export function CommandPalette({ trigger }: { trigger?: ReactElement }) {
  const open = paletteStore.use();
  const [q, setQ] = useState("");
  const tasks = useTasks();
  // R35: archive hides a project from the sidebar and the pickers; the sidebar's "Archived
  // projects" list is the way back in, so the palette never offers one.
  const projectList = useProjects();
  const projects = useMemo(() => (projectList.data ?? []).filter((p) => !p.archived), [projectList.data]);
  const counts = useProjectCounts();
  const labels = useLabels();
  const savedViews = useSavedViews();
  const theme = useThemeCycle();
  const openHandoff = useOpenHandoff();
  const chatLabel = useHandoffLabel();
  const sidebar = useSidebar();
  const { target } = useDetail();
  const selected = useSelectedId();
  const detailTask = useTask(target?.kind === "task" ? target.id : null);
  const selectedRow = selected && visibleRowIds().includes(selected) ? rowTask(selected) : null;
  const contextTask = target
    ? target.kind === "task" && !detailTask.error ? detailTask.data ?? null : null
    : selectedRow ? tasks.data ? tasks.data.find(t => t.id === selectedRow.id) ?? null : selectedRow : null;
  const actions = useTaskActions();
  const members = useMemberMap();
  const handoff = handoffContext(contextTask, actions.me);
  const focusEligible = focusModeStore.useEligible();

  const run = (fn: () => void) => () => {
    paletteStore.set(false);
    setQ("");
    fn();
  };

  const needle = q.trim().toLowerCase();
  const taskHits = useMemo(() => hits(tasks.data, needle, (t) => [t.title, t.id]), [needle, tasks.data]);
  // Notes and memories are only read once there is something to search for.
  const searching = open && needle !== "";
  const noteFiles = useNoteFiles({ enabled: searching });
  const memories = useAllMemories({ enabled: searching });
  const noteHits = useMemo(() => hits(noteFiles.data, needle, (n) => [n.title, n.path]), [needle, noteFiles.data]);
  const memoryHits = useMemo(() => hits(memories.data, needle, (m) => [m.title, m.id]), [needle, memories.data]);

  const finished = contextTask?.status === "done" || contextTask?.status === "cancelled";
  const remove = (task: Task) => {
    selectNeighbourOf(task.id);
    if (target?.kind === "task" && target.id === task.id) closeDetail();
    actions.remove(task);
  };
  const destinations = [{ id: null, title: "Inbox", key: "inbox" }, ...projects.map((p) => ({ id: p.id, title: p.title, key: p.id }))];

  const assignees = [...members.values()].filter((member) => member.id !== contextTask?.owner);
  // Only a search that starts a hand-off word or a member's name puts the hand-off above the rest.
  const namesHandoff =
    needle !== "" &&
    ["hand", "handoff", "hand off", "assign", ...assignees.flatMap((m) => [m.id, m.name, ...m.name.split(/\s+/)])].some((word) =>
      word.toLowerCase().startsWith(needle),
    );
  const handoffGroup = contextTask && handoff.canAssign && (
    <CommandGroup heading={`Hand off · ${contextTask.title}`}>
      {assignees.map(member => (
        <CommandItem key={member.id} value={`handoff:${member.id}`} keywords={["hand", "handoff", "assign", member.name, member.id]} onSelect={run(() => actions.setOwner(contextTask, member.id))} className={ITEM}>
          <MemberAvatar id={member.id} size="xs" />
          Hand off to {member.name}
          <Cli cmd={PALETTE_CLI.handoff} />
        </CommandItem>
      ))}
    </CommandGroup>
  );

  const ThemeIcon = theme.next === "dark" ? MoonIcon : theme.next === "light" ? SunIcon : MonitorIcon;

  return (
    <CommandDialog
      trigger={trigger}
      open={open}
      onOpenChange={(v) => {
        paletteStore.set(v);
        if (!v) setQ("");
      }}
      className="top-[clamp(1rem,12svh,6rem)] max-h-[calc(100svh-clamp(1rem,12svh,6rem)-1rem)] sm:max-w-xl"
      title="Command menu"
      description="Navigate, create and search"
    >
      <Command data-palette="" loop filter={(value, search, keywords) => defaultFilter(value, search, keywords) * weight(value)} className="min-h-0 **:data-[slot=command-input-wrapper]:shrink-0 **:data-[slot=command-input-wrapper]:p-2">
        <CommandInput placeholder="Type a command or search tasks…" value={q} onValueChange={setQ} />
        <CommandList className="min-h-0 max-h-[min(60svh,440px)] scroll-py-1.5">
          <CommandEmpty>
            <div className="flex flex-col items-center gap-1 text-foreground">
              <span>No results.</span>
              {needle && (
                <button className="text-xs text-foreground underline-offset-2 hover:underline" onClick={run(() => navigate(paths.search(q.trim())))}>
                  Search for “{q.trim()}”
                </button>
              )}
            </div>
          </CommandEmpty>

          {/* cmdk does not reorder groups, so a typed hand-off must sit first in the document. */}
          {namesHandoff && handoffGroup}

          {taskHits.length > 0 && (
            <CommandGroup heading="Tasks">
              {taskHits.map((t) => (
                <CommandItem key={t.id} value={`task ${t.title} ${t.id}`} onSelect={run(() => openTask(t.id))} className={ITEM}>
                  <ShardsGlyph.task className="text-muted-foreground" />
                  <span className="truncate">{t.title}</span>
                  <span className="ml-auto flex shrink-0 items-center gap-2">
                    <DueChip inactive={t.status === "done" || t.status === "cancelled"} due={t.due} recur={t.recur} />
                    <PriorityFlag priority={t.priority} />
                  </span>
                </CommandItem>
              ))}
            </CommandGroup>
          )}

          {noteHits.length > 0 && (
            <CommandGroup heading="Notes">
              {noteHits.map((n) => (
                <CommandItem key={n.path} value={`note ${n.title} ${n.path}`} onSelect={run(() => navigate(`${paths.notes()}?p=${encodeURIComponent(n.path)}`))} className={ITEM}>
                  <ShardsGlyph.note className="text-muted-foreground" />
                  <span className="truncate">{n.title}</span>
                  <span className="ml-auto truncate text-xs text-muted-foreground">{n.folder}</span>
                </CommandItem>
              ))}
            </CommandGroup>
          )}

          {memoryHits.length > 0 && (
            <CommandGroup heading="Memories">
              {memoryHits.map((m) => (
                <CommandItem key={m.id} value={`memory ${m.title} ${m.id}`} onSelect={run(() => navigate(paths.memories(m.id)))} className={ITEM}>
                  <ShardsGlyph.memory className="text-muted-foreground" />
                  <span className="truncate">{m.title}</span>
                </CommandItem>
              ))}
            </CommandGroup>
          )}

          <CommandGroup heading="Actions">
            {focusEligible && <CommandItem value="focus mode toggle" onSelect={run(() => focusModeStore.toggle())} className={ITEM}><ShardsGlyph.focus />Toggle Focus<Kbd keys={"mod+\\"} className="ml-auto" /></CommandItem>}
            <CommandItem value="add task create new" onSelect={run(() => openQuickAdd())} className={ITEM}>
              <ShardsGlyph.add />
              Add task
              <Cli cmd={PALETTE_CLI.addTask} />
              <Kbd keys="q" />
            </CommandItem>
            <CommandItem value={chatLabel === "Chat" ? "chat with an agent" : "prepare agent handoff"} keywords={["ask", "research", "review", chatLabel === "Chat" ? "handoff" : "chat", "copy"]} onSelect={run(() => openHandoff())} className={ITEM}>
              <MessageSquareIcon />
              {chatLabel}
              <Kbd keys="mod+j" className="ml-auto" />
            </CommandItem>
            <CommandItem value="add memory create new" keywords={["new", "memory", "remember"]} onSelect={run(() => navigate(`${paths.memories()}?new=1`))} className={ITEM}>
              <ShardsGlyph.memory />
              Add memory
            </CommandItem>
            <CommandItem value="recall playground" keywords={["recall", "search", "memory"]} onSelect={run(() => navigate(`${paths.memories()}?tab=recall`))} className={ITEM}>
              <ShardsGlyph.memory />
              Recall playground
            </CommandItem>
            <CommandItem value="save current view as saved view" keywords={["save", "view", "filter", "query"]} onSelect={run(() => openNewView({ fromCurrent: true }))} className={ITEM}>
              <ShardsGlyph.view />
              Save current view
            </CommandItem>
            <CommandItem value="manage views saved views" keywords={["manage", "views", "import", "export"]} onSelect={run(openManageViews)} className={ITEM}>
              <SlidersHorizontalIcon />
              Manage views
            </CommandItem>
            <CommandItem value="add project create new" keywords={["new", "project", "create", "add"]} onSelect={run(() => openAddProject())} className={ITEM}>
              <FolderPlusIcon />
              Add project
            </CommandItem>
            {needle && (
              <CommandItem value={`search everywhere ${q}`} onSelect={run(() => navigate(paths.search(q.trim())))} className={ITEM}>
                <ShardsGlyph.search />
                Search for “{q.trim()}”
                <Cli cmd={PALETTE_CLI.searchEverywhere} />
              </CommandItem>
            )}
            <CommandItem value={`theme toggle dark light system ${theme.next}`} onSelect={run(theme.cycle)} className={ITEM}>
              <ThemeIcon />
              Switch to {theme.next} theme
            </CommandItem>
            <CommandItem value="toggle sidebar" onSelect={run(sidebar.toggleSidebar)} className={ITEM}>
              <PanelLeftIcon />
              Toggle sidebar
              <Kbd keys="mod+b" className="ml-auto" />
            </CommandItem>
            <CommandItem value="keyboard shortcuts help" onSelect={run(openShortcuts)} className={ITEM}>
              <KeyboardIcon />
              Keyboard shortcuts
              <Kbd keys="shift+?" className="ml-auto" />
            </CommandItem>
            {contextTask && handoff.canTakeBack && <CommandItem value="take back release handoff" onSelect={run(() => actions.release(contextTask))} className={ITEM}><ShardsGlyph.release />Take back<Cli cmd={PALETTE_CLI.takeBack} /></CommandItem>}
          </CommandGroup>

          {/* After Actions: Enter on an empty search must never edit the selected task. */}
          {!namesHandoff && handoffGroup}

          {contextTask && (
            <CommandGroup heading={contextTask.title}>
              <CommandItem value="task-action:complete" keywords={finished ? ["reopen"] : ["complete", "done", "finish"]} onSelect={run(() => (finished ? actions.reopen(contextTask) : completeAnimated(contextTask, actions.complete)))} className={ITEM}>
                {finished ? <RotateCcwIcon /> : <CheckIcon />}
                {finished ? "Reopen" : "Complete"}
              </CommandItem>
              {PRIORITIES.map((p) => (
                <CommandItem key={p} value={`task-action:priority:${p}`} keywords={["priority", p]} onSelect={run(() => actions.setPriority(contextTask, p))} className={ITEM}>
                  <PriorityFlag priority={p} hideLow={false} />
                  Set priority: {p}
                </CommandItem>
              ))}
              {quickDates().map((d) => (
                <CommandItem key={d.label} value={`task-action:due:${d.label}`} keywords={["due", "schedule", d.label]} onSelect={run(() => actions.schedule(contextTask, d.date ? moveDueToDay(contextTask.due, d.date) : null))} className={ITEM}>
                  <d.icon />
                  Due: {d.label}
                </CommandItem>
              ))}
              {destinations.map((d) => (
                <CommandItem key={d.key} value={`task-action:move:${d.key}`} keywords={["move", d.id ? d.title : "inbox"]} onSelect={run(() => actions.moveTo(contextTask, d.id, null, d.title))} className={ITEM}>
                  {d.id ? <ProjectDot id={d.id} /> : <InboxIcon />}
                  Move to {d.title}
                </CommandItem>
              ))}
              <CommandItem value="task-action:duplicate" keywords={["duplicate", "copy"]} onSelect={run(() => void actions.duplicate(contextTask))} className={ITEM}>
                <CopyIcon />
                Duplicate
              </CommandItem>
              <CommandItem value="task-action:delete" keywords={["delete", "remove"]} onSelect={run(() => remove(contextTask))} className={ITEM}>
                <Trash2Icon />
                Delete
              </CommandItem>
            </CommandGroup>
          )}

          <CommandSeparator />
          <CommandGroup heading="Go to">
            {NAV.map((n) => {
              const r = ROUTES[n];
              return (
                <CommandItem key={n} value={`go ${r.title}`} onSelect={run(() => navigate((paths[n as "inbox"] as () => string)()))} className={ITEM}>
                  <r.icon />
                  {r.title}
                  {ROUTE_CLI[n] ? <Cli cmd={ROUTE_CLI[n]} /> : null}
                  {r.hotkey && <Kbd keys={r.hotkey} className={ROUTE_CLI[n] ? undefined : "ml-auto"} />}
                </CommandItem>
              );
            })}
          </CommandGroup>

          {savedViews.views.length > 0 && (
            <CommandGroup heading="Views">
              {savedViews.views.map((v, i) => (
                <CommandItem key={v.id} value={`go view ${v.name} ${v.id}`} keywords={["view", "saved", v.name]} onSelect={run(() => navigate(paths.view(v.id)))} className={ITEM}>
                  <ShardsGlyph.view className="text-muted-foreground" />
                  Go to view: {v.name}
                  {i === 0 && <Kbd keys="g v" className="ml-auto" />}
                </CommandItem>
              ))}
            </CommandGroup>
          )}

          {projects.length > 0 && (
            <CommandGroup heading="Projects">
              {projects.map((p) => (
                <CommandItem key={p.id} value={`project ${p.title} ${p.id}`} onSelect={run(() => navigate(paths.project(p.id)))} className={ITEM}>
                  <ProjectDot id={p.id} icon={p.icon ?? null} />
                  {p.title}
                  <span className="ml-auto text-xs text-muted-foreground tabular-nums">{(counts ? counts.get(p.id) : p.open_count) || ""}</span>
                </CommandItem>
              ))}
            </CommandGroup>
          )}

          {labels.length > 0 && (
            <CommandGroup heading="Labels">
              {labels.map((l) => (
                <CommandItem key={l.name} value={`label ${l.name}`} onSelect={run(() => navigate(paths.label(l.name)))} className={ITEM}>
                  <ShardsGlyph.label className="text-muted-foreground" />
                  {l.name}
                  <span className="ml-auto text-xs text-muted-foreground tabular-nums">{l.count}</span>
                </CommandItem>
              ))}
            </CommandGroup>
          )}
        </CommandList>
        <div className="flex shrink-0 items-center gap-3 border-t px-3 py-2 text-xs text-foreground">
          <span className="flex items-center gap-1">
            <Kbd keys="arrowup" />
            <Kbd keys="arrowdown" /> navigate
          </span>
          <span className="flex items-center gap-1">
            <Kbd keys="enter" /> open
          </span>
          <span className="ml-auto flex items-center gap-1">
            <Kbd keys="esc" /> close
          </span>
        </div>
      </Command>
    </CommandDialog>
  );
}
