import type { IconComponent } from "@/components/shared/ShardsIcon";
/**
 * Route table: route name → title, icon and lazily loaded view. Views are named exports in
 * `src/views/<area>/<View>.tsx`, take no props, and read params via `useRouteParams()`.
 */
import { ShardsGlyph } from "@/components/shared/ShardsIcon";
import { lazy, type ComponentType, type LazyExoticComponent } from "react";
import type { RouteName } from "@/lib/router";

export interface RouteViewProps {
  focusAtEntry: Element | null;
}

export interface RouteDef {
  title: string;
  icon: IconComponent;
  /** Hotkey sequence to jump here (`g i`). */
  hotkey?: string;
  /** The view draws its own panels, so its title row sits on the frame, never inside one. */
  ownPanels?: boolean;
  view: LazyExoticComponent<ComponentType<RouteViewProps>> & { preload: () => Promise<unknown> };
}

/** `lazy` for a named export, plus a `preload()` for hover intent. */
function named<M extends Record<string, unknown>>(load: () => Promise<M>, key: keyof M) {
  const view = lazy(async () => ({ default: (await load())[key] as ComponentType<RouteViewProps> }));
  return Object.assign(view, { preload: load });
}

export const ROUTES: Record<RouteName, RouteDef> = {
  inbox: {
    title: "Inbox",
    icon: ShardsGlyph.inbox,
    hotkey: "g i",
    view: named(() => import("@/views/tasks/InboxView"), "InboxView"),
  },
  today: {
    title: "Today",
    icon: ShardsGlyph.today,
    hotkey: "g t",
    view: named(() => import("@/views/tasks/TodayView"), "TodayView"),
  },
  upcoming: {
    title: "Upcoming",
    icon: ShardsGlyph.upcoming,
    hotkey: "g u",
    view: named(() => import("@/views/tasks/UpcomingView"), "UpcomingView"),
  },
  waiting: {
    title: "Waiting on me",
    icon: ShardsGlyph.waiting,
    hotkey: "g w",
    view: named(() => import("@/views/tasks/WaitingView"), "WaitingView"),
  },
  completed: {
    title: "Completed",
    icon: ShardsGlyph.done,
    view: named(() => import("@/views/tasks/CompletedView"), "CompletedView"),
  },
  project: {
    title: "Project",
    icon: ShardsGlyph.project,
    view: named(() => import("@/views/tasks/ProjectView"), "ProjectView"),
  },
  label: {
    title: "Label",
    icon: ShardsGlyph.label,
    view: named(() => import("@/views/tasks/LabelView"), "LabelView"),
  },
  view: {
    title: "View",
    icon: ShardsGlyph.view,
    view: named(() => import("@/views/tasks/SavedViewPage"), "SavedViewPage"),
  },
  search: {
    title: "Search",
    icon: ShardsGlyph.search,
    hotkey: "/",
    view: named(() => import("@/views/tasks/SearchView"), "SearchView"),
  },
  agents: {
    title: "Agents",
    icon: ShardsGlyph.agent,
    hotkey: "g a",
    view: named(() => import("@/views/agents/AgentsView"), "AgentsView"),
  },
  memories: {
    title: "Memories",
    icon: ShardsGlyph.memory,
    hotkey: "g m",
    ownPanels: true,
    view: named(() => import("@/views/memories/MemoriesView"), "MemoriesView"),
  },
  scratch: {
    title: "Scratchpads",
    icon: ShardsGlyph.scratch,
    hotkey: "g s",
    view: named(() => import("@/views/scratch/ScratchView"), "ScratchView"),
  },
  notes: {
    title: "Notes",
    icon: ShardsGlyph.note,
    hotkey: "g n",
    ownPanels: true,
    view: named(() => import("@/views/notes/NotesView"), "NotesView"),
  },
  settings: {
    title: "Settings",
    icon: ShardsGlyph.settings,
    hotkey: "g ,",
    view: named(() => import("@/views/settings/SettingsView"), "SettingsView"),
  },
};

/** Preload a route's chunk (hover intent in the sidebar). */
export function preloadRoute(name: RouteName) {
  void ROUTES[name].view.preload().catch(() => {});
}
