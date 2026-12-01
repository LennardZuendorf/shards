/**
 * Where a task lives and whether it is in sync: a quiet chip in list rows, a sentence in the
 * detail pane. A local task shows nothing. The label carries the meaning (colour only supports
 * it), the full sentence is the tooltip and the screen-reader text.
 */
import { CircleHelpIcon, CloudCheckIcon, CloudUploadIcon, PencilOffIcon, TriangleAlertIcon, type LucideIcon } from "lucide-react";
import { syncBadge, type SyncBadgeTone } from "@/lib/todoist";
import type { Task, TaskSyncState } from "@/lib/types";
import { cn } from "@/lib/utils";

const ICON: Record<TaskSyncState, LucideIcon> = {
  synced: CloudCheckIcon,
  pending: CloudUploadIcon,
  diverged: PencilOffIcon,
  conflict: TriangleAlertIcon,
  unknown: CircleHelpIcon,
};

const TONE: Record<SyncBadgeTone, string> = {
  quiet: "text-muted-foreground",
  info: "text-status-working",
  warn: "text-warning",
  danger: "text-destructive",
};

export function SyncBadge({ task, variant = "chip", className }: { task: Pick<Task, "source" | "sync_state">; variant?: "chip" | "detail"; className?: string }) {
  const badge = syncBadge(task);
  if (!badge) return null;
  const Icon = ICON[badge.state];
  const detail = variant === "detail";
  return (
    <span
      data-sync-state={badge.state}
      title={badge.description}
      className={cn("inline-flex items-center gap-1 text-xs", detail ? "flex-wrap" : "whitespace-nowrap", TONE[badge.tone], className)}
    >
      <Icon aria-hidden className="size-3 shrink-0" />
      <span>{badge.label}</span>
      {detail ? (
        <span className="font-normal text-muted-foreground">{badge.description}</span>
      ) : (
        <span className="sr-only">{`. ${badge.description}`}</span>
      )}
    </span>
  );
}
