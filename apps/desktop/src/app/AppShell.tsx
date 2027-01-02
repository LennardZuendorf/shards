import { ScrollPane } from "@/components/shared/ScrollPane";
import { useQueryClient } from "@tanstack/react-query";
import { CloudOffIcon, MessageSquareIcon, RotateCwIcon, TriangleAlertIcon } from "lucide-react";
import { HandoffComposer } from "@/components/agent/HandoffComposer";
import { useHandoffLabel, useOpenHandoff } from "@/components/agent/handoff-context";
import { ShardsGlyph } from "@/components/shared/ShardsIcon";
import { Component, Suspense, useEffect, useLayoutEffect, useMemo, useRef, useState, type ComponentProps, type ReactNode } from "react";
import { EmptyState } from "@/components/shared/EmptyState";
import { DeleteTaskConfirm } from "@/components/task/DeleteTaskConfirm";
import { TakeBackConfirm } from "@/components/task/TakeBackConfirm";
import { Kbd } from "@/components/shared/Kbd";
import { Button } from "@/components/ui/button";
import { Separator } from "@/components/ui/separator";
import { SidebarInset, SidebarProvider, SidebarTrigger, useSidebar } from "@/components/ui/sidebar";
import { Skeleton } from "@/components/ui/skeleton";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { DETAIL_MODAL, useHotkey } from "@/lib/hotkeys";
import { readSidebarOpen, writeSidebarOpen } from "@/lib/nav";
import { useHostStatus, useProjects, useTasks } from "@/lib/hooks";
import { runLastUndo, useVaultEvents } from "@/lib/query";
import { navigate, paths, useRoute, type RouteMatch, type RouteName } from "@/lib/router";
import { recallScroll, rememberScroll, restoreScrollTop } from "@/lib/scroll-memory";
import { StaleReadBanner } from "@/components/shared/StaleReadBanner";
import { CallError, runtime } from "@/lib/transport";
import { cn } from "@/lib/utils";
import { CommandPalette } from "./CommandPalette";
import { AddProjectDialog } from "@/components/task/AddProjectDialog";
import { closeDetail, useDetail } from "./detail";
import { DetailPane } from "./DetailPane";
import { HEADER_ACTIONS_ID, setHeaderActionsEl, useHeaderTitleOverride } from "./header";
import { QuickAdd } from "./QuickAdd";
import { GO_ROUTES } from "./nav-lists";
import { Reminders } from "./Reminders";
import { openQuickAdd } from "./quickadd-store";
import { closeAddProjectFrom, useAddProjectState } from "./project-dialog-store";
import { ROUTES } from "./routes";
import { ShortcutsDialog } from "./ShortcutsDialog";
import { AppSidebar } from "./Sidebar";
import { paletteStore, shortcutsStore } from "./ui-store";
import { focusModeStore } from "./focus-mode";

/* -------------------------------------------------------------- header */

function useBreadcrumb(route: RouteMatch): { parent?: string; title: string } {
  const projects = useProjects();
  const override = useHeaderTitleOverride();
  const def = ROUTES[route.name];
  if (route.name === "project") {
    const p = projects.data?.find((x) => x.id === route.params.id);
    return { parent: "Projects", title: override ?? p?.title ?? "Project" };
  }
  if (route.name === "label") return { parent: "Labels", title: override ?? route.params.name ?? "Label" };
  return { title: override ?? def.title };
}

function ToggleSidebarButton() {
  const { state, isMobile, openMobile } = useSidebar();
  const expanded = isMobile ? openMobile : state === "expanded";
  return (
    <Tooltip>
      <TooltipTrigger render={<SidebarTrigger aria-expanded={expanded} className="text-muted-foreground" />} />
      <TooltipContent side="bottom">
        {expanded ? "Hide" : "Show"} sidebar <Kbd keys="mod+b" inverted className="ml-1" />
      </TooltipContent>
    </Tooltip>
  );
}

/** Global search: an icon on the frame. `⌘K` runs the same palette. */
function SearchButton(props: ComponentProps<typeof Button>) {
  return (
    <Tooltip>
      <TooltipTrigger render={<Button variant="ghost" size="icon-sm" aria-label="Search" aria-haspopup="dialog" {...props}>
          <ShardsGlyph.search />
        </Button>} />
      <TooltipContent side="bottom">
        Search <Kbd keys="mod+k" inverted className="ml-1" />
      </TooltipContent>
    </Tooltip>
  );
}

function AddTaskButton(props: ComponentProps<typeof Button>) {
  return (
    <Tooltip>
      <TooltipTrigger render={<Button variant="ghost" size="icon-sm" aria-label="Add task" onClick={() => openQuickAdd()} {...props}>
          <ShardsGlyph.add />
        </Button>} />
      <TooltipContent side="bottom">
        Add task <Kbd keys="q" inverted className="ml-1" />
      </TooltipContent>
    </Tooltip>
  );
}

function HandoffButton() {
  const open = useOpenHandoff();
  const chatLabel = useHandoffLabel();
  return (
    <Tooltip>
      <TooltipTrigger render={<Button variant="ghost" size="icon-sm" aria-label={chatLabel} aria-haspopup="dialog" onClick={() => open()}>
        <MessageSquareIcon />
      </Button>} />
      <TooltipContent side="bottom">
        {chatLabel} <Kbd keys="mod+j" inverted className="ml-1" />
      </TooltipContent>
    </Tooltip>
  );
}

function WindowToolbar({ focus }: { focus: boolean }) {
  return (
    <header
      aria-label="Window toolbar"
      aria-hidden={focus || undefined}
      data-tauri-drag-region=""
      data-window-toolbar=""
      className="titlebar-drag fixed inset-x-0 top-0 z-30 flex h-(--sh-window-titlebar) items-center gap-2 bg-(--sh-frame) pr-3 pl-[84px] text-muted-foreground"
    >
      {!focus && <ToggleSidebarButton />}
      <span className="ml-auto" />
      <CommandPalette trigger={focus ? undefined : <SearchButton />} />
      {!focus && <HandoffButton />}
      <QuickAdd trigger={focus ? undefined : <AddTaskButton />} />
    </header>
  );
}

function Header({ windowToolbar }: { windowToolbar: boolean }) {
  const route = useRoute();
  const crumb = useBreadcrumb(route);
  const def = ROUTES[route.name];
  const compactHeading = route.name === "notes" || route.name === "memories" || route.name === "scratch"
    || (route.name === "agents" && !!route.params.id);
  const BreadcrumbTitle = compactHeading ? "h1" : "span";
  return (
    <header
      data-tauri-drag-region="deep"
      className="titlebar-drag z-20 flex min-h-12 shrink-0 flex-wrap items-center gap-x-2 gap-y-1 px-3 max-sm:py-2"
    >
      {!windowToolbar && <>
        <ToggleSidebarButton />
        <Separator orientation="vertical" className="mr-1 h-4! self-center!" />
      </>}
      <nav aria-label="Breadcrumb" className="flex min-w-0 flex-1 items-center gap-1.5 text-sm">
        {crumb.parent ? (
          <>
            <span className="hidden text-muted-foreground sm:inline">{crumb.parent}</span>
            <span className="hidden text-muted-foreground/50 sm:inline">/</span>
          </>
        ) : (
          <def.icon className="size-4 shrink-0 text-muted-foreground" />
        )}
        <BreadcrumbTitle className="truncate font-semibold tracking-tight">{crumb.title}</BreadcrumbTitle>
      </nav>
      <div className="ml-auto flex items-center gap-1 max-sm:contents">
        {/* Below 640px the view's actions take their own row, so the title keeps the first one. */}
        <div id={HEADER_ACTIONS_ID} ref={setHeaderActionsEl} className="flex items-center gap-1 empty:hidden max-sm:order-last max-sm:basis-full max-sm:flex-wrap max-sm:justify-end" />
        <div className="flex items-center gap-1 max-sm:ml-auto">
          {!windowToolbar && <SearchButton onClick={() => paletteStore.toggle()} />}
          {!windowToolbar && <HandoffButton />}
          {!windowToolbar && <AddTaskButton />}
        </div>
      </div>
    </header>
  );
}

/* ---------------------------------------------------------- view frame */

class ViewBoundary extends Component<{ children: ReactNode; resetKey: string }, { error: Error | null; key: string }> {
  state = { error: null as Error | null, key: this.props.resetKey };
  static getDerivedStateFromError(error: Error) {
    return { error };
  }
  static getDerivedStateFromProps(p: { resetKey: string }, s: { key: string }) {
    return p.resetKey !== s.key ? { error: null, key: p.resetKey } : null;
  }
  render() {
    if (!this.state.error) return this.props.children;
    return (
      <EmptyState
        icon={TriangleAlertIcon}
        tone="muted"
        title="This view hit an error"
        description={<code className="text-xs">{this.state.error.message}</code>}
        action={
          <Button variant="outline" size="sm" onClick={() => this.setState({ error: null })}>
            <RotateCwIcon /> Try again
          </Button>
        }
      />
    );
  }
}

function ViewSkeleton() {
  return (
    <div className="mx-auto w-full max-w-3xl space-y-3 px-6 py-8">
      <Skeleton className="h-7 w-40" />
      {Array.from({ length: 6 }, (_, i) => (
        <div key={i} className="flex items-center gap-3 py-1.5">
          <Skeleton className="size-[18px] rounded-full" />
          <Skeleton className={["h-4 w-1/2", "h-4 w-5/6", "h-4 w-2/3"][i % 3]} />
        </div>
      ))}
    </div>
  );
}

function OfflineBanner() {
  const tasks = useTasks();
  const client = useQueryClient();
  const err = tasks.error;
  if (!(err instanceof CallError) || !err.offline) return null;
  return (
    <div className="flex items-center gap-3 border-b border-border bg-muted px-4 py-2 text-sm">
      <CloudOffIcon className="size-4 shrink-0 text-destructive" />
      <span className="min-w-0 flex-1 truncate">
        Can’t reach the Shards host.
        {runtime() === "browser" && (
          <span className="text-muted-foreground">
            {" "}
            Start it with <code className="rounded bg-muted px-1 font-mono text-xs">cargo run -p shards-host</code>.
          </span>
        )}
      </span>
      <Button variant="outline" size="xs" onClick={() => void client.invalidateQueries()}>
        <RotateCwIcon /> Retry
      </Button>
    </div>
  );
}

function RouteView() {
  const route = useRoute();
  const View = ROUTES[route.name].view;
  // Search may load after the operator has already focused a toolbar control or dialog.
  const focusAtEntry = useMemo(
    () => route.name === "search" && typeof document !== "undefined" ? document.activeElement : null,
    [route.name],
  );
  return (
    <ViewBoundary resetKey={route.path}>
      <Suspense fallback={<ViewSkeleton />}>
        <View key={route.name} focusAtEntry={focusAtEntry} />
      </Suspense>
    </ViewBoundary>
  );
}

/* ------------------------------------------------------- scroll memory */

/**
 * Keeps `#main`'s offset per route path, so returning to a view returns you to where you were.
 * The offset is tracked by a scroll listener rather than read at navigation: by the time a layout
 * effect's cleanup runs, React has already swapped the old view out of the scroller.
 */
function useScrollMemory(route: RouteMatch) {
  const main = useRef<HTMLDivElement | null>(null);
  /** Which path owns the scroller right now, and the offset last seen on it. */
  const owner = useRef({ path: route.path, top: 0 });

  useEffect(() => {
    const el = main.current;
    if (!el) return;
    const onScroll = () => {
      owner.current.top = el.scrollTop;
    };
    el.addEventListener("scroll", onScroll, { passive: true });
    return () => el.removeEventListener("scroll", onScroll);
  }, []);

  useLayoutEffect(() => {
    const el = main.current;
    if (!el) return;
    // A path with no memory is a first visit: open at the top instead of inheriting the offset of
    // the view we just left. `restoreScrollTop` retries while the incoming view is a skeleton.
    const stopRestoring = restoreScrollTop(el, recallScroll(route.path) ?? 0);
    owner.current = { path: route.path, top: 0 };
    return () => {
      rememberScroll(owner.current.path, owner.current.top);
      stopRestoring();
    };
  }, [route.path]);

  return main;
}

/* ------------------------------------------------------- global hotkeys */

// One nav list (lib/nav.ts) drives the chords. `/` for Search is bound in GlobalHotkeys.
const GO = GO_ROUTES;

function NavHotkey({ name }: { name: RouteName }) {
  const r = ROUTES[name];
  useHotkey(r.hotkey ?? "", () => navigate((paths[name as "inbox"] as () => string)()), {
    description: `Go to ${r.title}`,
    group: "Navigation",
    enabled: !!r.hotkey,
  });
  return null;
}

function GlobalHotkeys() {
  const { toggleSidebar } = useSidebar();
  const { target } = useDetail();
  const openHandoff = useOpenHandoff();
  const chatLabel = useHandoffLabel();
  const desktop = runtime() === "tauri";
  // Not while typing: navigating unmounts editors and would drop their text.
  useHotkey("mod+,", () => navigate(paths.settings()), { description: "Open settings", group: "General", enabled: desktop, allowInInput: false, modal: DETAIL_MODAL });
  useHotkey("mod+n", () => openQuickAdd(), { description: "Quick add", group: "General", enabled: desktop, modal: DETAIL_MODAL });
  useHotkey("mod+k", () => paletteStore.toggle(), { description: "Command menu", group: "General", modal: `[data-palette], ${DETAIL_MODAL}` });
  useHotkey("mod+j", () => openHandoff(), { description: chatLabel, group: "General", modal: DETAIL_MODAL });
  useHotkey("shift+?", () => shortcutsStore.toggle(), { description: "Keyboard shortcuts", group: "General", modal: `[data-shortcuts], ${DETAIL_MODAL}` });
  useHotkey("/", () => navigate(paths.search()), { description: "Search", group: "Navigation" });
  useHotkey("mod+z", () => runLastUndo(), { description: "Undo last action", group: "General", allowInInput: false, modal: DETAIL_MODAL });
  useHotkey("[", toggleSidebar, { description: "Toggle sidebar", group: "General", modal: '[data-mobile="true"]' });
  useHotkey(
    "escape",
    () => {
      // Let an open dialog/menu consume Escape first.
      if (!document.querySelector('[role="dialog"][data-open], [role="menu"][data-open]')) closeDetail();
    },
    { enabled: !!target, allowDefault: true },
  );
  return (
    <>
      {GO.map((n) => (
        <NavHotkey key={n} name={n} />
      ))}
    </>
  );
}

/* ---------------------------------------------------------------- shell */

/** Sidebar + header + routed view + right detail pane, plus the global overlays. */
/**
 * The palette's "Add project" entry (and any other store caller) opens this one dialog.
 * `key={nonce}` mounts it fresh on every open, so a cancelled title never comes back.
 */
function AddProjectFromStore() {
  const { open, nonce } = useAddProjectState();
  return (
    <AddProjectDialog
      key={nonce}
      open={open}
      onOpenChange={(v) => {
        if (!v) closeAddProjectFrom(nonce);
      }}
    />
  );
}

export function AppShell() {
  const status = useHostStatus();
  return (
    <HandoffComposer status={status.isError ? null : status.data} loading={status.isLoading} refresh={async () => {
      const result = await status.refetch();
      return result.isSuccess ? result.data : null;
    }}>
      <Shell />
    </HandoffComposer>
  );
}

function Shell() {
  useVaultEvents();
  const focus = focusModeStore.use();
  const route = useRoute();
  const mainRef = useScrollMemory(route);
  const windowToolbar = typeof document !== "undefined" && document.documentElement.dataset.macosTitlebar === "overlay";
  // Under the macOS overlay the title row is the panel's first row, unless the view draws its own.
  const headerInPanel = windowToolbar && !ROUTES[route.name].ownPanels;
  // The shadcn provider only writes a cookie and never reads it; own the state so it survives restarts.
  const [sidebarOpen, setSidebarOpen] = useState(readSidebarOpen);
  return (
    <SidebarProvider
      className={cn("h-svh overflow-hidden bg-(--sh-frame) md:px-2 md:pb-2", focus && "flint-focus md:pt-2")}
      open={sidebarOpen}
      onOpenChange={(v) => {
        setSidebarOpen(v);
        writeSidebarOpen(v);
      }}
    >
      {windowToolbar && <WindowToolbar focus={focus} />}
      <div className={cn("contents", focus && "hidden!")}><AppSidebar /></div>
      {/* One frame: the toolbar row, then the panels with 8px between them. */}
      <SidebarInset className="min-h-0 min-w-0 bg-(--sh-frame)">
        {!focus && !headerInPanel && <Header windowToolbar={windowToolbar} />}
        <div className="flex min-h-0 min-w-0 flex-1">
          <div data-panel="" className="flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden rounded-t-(--radius-sheet) bg-card md:rounded-b-(--radius-sheet)">
            {!focus && headerInPanel && <Header windowToolbar />}
            <OfflineBanner />
            <StaleReadBanner />
            <ScrollPane id="main" label="Main content" viewportRef={mainRef} viewportClassName="relative" contentClassName="h-full">
              <RouteView />
            </ScrollPane>
          </div>
          <DetailPane />
        </div>
      </SidebarInset>
      <GlobalHotkeys />
      <Reminders />
      {!windowToolbar && <QuickAdd />}
      <AddProjectFromStore />
      {!windowToolbar && <CommandPalette />}
      <ShortcutsDialog />
      <DeleteTaskConfirm />
      <TakeBackConfirm />
    </SidebarProvider>
  );
}
