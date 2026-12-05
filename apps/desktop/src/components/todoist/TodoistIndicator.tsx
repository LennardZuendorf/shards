/**
 * The sidebar footer row for Todoist sync: a state dot, the words ("Synced 2 min ago") and one
 * action. A press runs Sync now; with no token it opens Settings instead. Hidden until a
 * `[todoist]` section exists, on a host that predates the tools and while the host is unreachable
 * (the footer already says Offline), so a vault that does not use Todoist sees nothing.
 */
import { ShardsGlyph } from "@/components/shared/ShardsIcon";
import { useTodoistStatus } from "@/lib/hooks";
import { useNow } from "@/lib/now";
import { todoistDisplay, todoistLabel, type TodoistDisplay } from "@/lib/todoist";
import { cn } from "@/lib/utils";
import { openTodoistSettings, useTodoistActions, useTodoistSyncing } from "./hooks";

// `unreachable` is hidden too: the footer's own Live/Offline line already says the host is gone, and a
// vault that never used Todoist must not show a Todoist row because one status read failed.
const HIDDEN: readonly TodoistDisplay[] = ["loading", "unsupported", "not_configured", "unreachable"];

const DOT: Record<TodoistDisplay, string> = {
  idle: "bg-success",
  running: "bg-status-working motion-safe:animate-pulse-dot",
  error: "bg-destructive",
  no_token: "bg-warning",
  off: "bg-muted-foreground/50",
  unreachable: "bg-muted-foreground/50",
  loading: "bg-muted-foreground/50",
  unsupported: "bg-muted-foreground/50",
  not_configured: "bg-muted-foreground/50",
};

export function TodoistIndicator() {
  const { data } = useTodoistStatus();
  const syncing = useTodoistSyncing();
  const { sync } = useTodoistActions();
  const now = useNow();
  const display = todoistDisplay(data, syncing);
  if (HIDDEN.includes(display)) return null;

  const status = data?.ok ? data.status : null;
  const text = `Todoist · ${todoistLabel(display, status, now)}`;
  const noToken = display === "no_token";
  const detail = display === "error" ? status?.last_error : null;
  const action = noToken ? "Press to add one in Settings." : display === "error" ? "Press to try again." : "Press to sync now.";
  const label = [text, detail, action].filter(Boolean).join(". ").replace(/\.\.+/g, ".");
  const running = display === "running";

  return (
    <button
      type="button"
      aria-label={label}
      aria-busy={running || undefined}
      title={detail ?? undefined}
      onClick={() => {
        if (running) return;
        if (noToken) openTodoistSettings();
        else void sync();
      }}
      className={cn(
        "group/todoist flex h-7 w-full min-w-0 items-center gap-2 rounded-md px-1.5 text-xs text-muted-foreground outline-none",
        "hover:bg-sidebar-accent hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring",
        running && "cursor-progress",
      )}
    >
      <span aria-hidden data-todoist-dot className={cn("size-1.5 shrink-0 rounded-full", DOT[display])} />
      <span className="min-w-0 flex-1 truncate text-left">{text}</span>
      <ShardsGlyph.sync aria-hidden className={cn("size-3 shrink-0 opacity-60 group-hover/todoist:opacity-100", running && "motion-safe:animate-spin")} />
    </button>
  );
}
