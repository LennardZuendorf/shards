/** A Table group row (ttv/15): a sticky row header; level 1 is an inset pill with roll-ups. */
import { ChevronRightIcon, HandIcon } from "lucide-react";
import type { ReactNode } from "react";
import type { GroupRow as PipelineGroupRow } from "@/lib/task-pipeline";
import { cn } from "@/lib/utils";
import type { TaskGroupSpec } from "../TaskList";
import { rollup } from "./table-state";

export const HEADER_HEIGHT = 40;
export const GROUP_L1_HEIGHT = 48;

export interface GroupRowProps {
  row: PipelineGroupRow<TaskGroupSpec>;
  colSpan: number;
  /** 1 for the outermost shown header. */
  level: number;
  /** Sticky offset from the scroller top. */
  top: number;
  aria: { level?: number; rowIndex?: number };
  onToggle: () => void;
}

export function GroupRow({ row, colSpan, level, top, aria, onToggle }: GroupRowProps) {
  const g = row.group;
  const def = g.def as TaskGroupSpec | undefined;
  const title: ReactNode = def?.title ?? g.title;
  const name = typeof title === "string" ? title : (g.label ?? g.title ?? "group");
  const collapsible = g.collapsible;
  const outer = level <= 1;
  const r = outer ? rollup(g.tasks) : null;
  const chevron = collapsible ? (
    <button
      type="button"
      onClick={onToggle}
      aria-expanded={!row.collapsed}
      aria-label={`${row.collapsed ? "Expand" : "Collapse"} ${name}`}
      className="inline-flex size-6 shrink-0 items-center justify-center rounded text-muted-foreground hover:bg-foreground/[0.06] hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none"
    >
      <ChevronRightIcon className={cn("size-3.5 transition-transform duration-150", !row.collapsed && "rotate-90")} />
    </button>
  ) : (
    <span aria-hidden className="size-6 shrink-0" />
  );
  const heading = (
    <>
      {chevron}
      <span className={cn("min-w-0 truncate", outer ? "text-[14.5px] font-semibold tracking-tight" : "text-[13.5px] font-medium", def?.dim && "font-medium text-muted-foreground", def?.tone === "danger" && "text-due-overdue")}>{title}</span>
      {g.count > 0 && <span className="shrink-0 font-mono text-xs text-muted-foreground tabular-nums">{g.count}</span>}
    </>
  );
  return (
    <tr data-group-row={g.key} aria-level={aria.level} aria-expanded={aria.level !== undefined && collapsible ? !row.collapsed : undefined} aria-rowindex={aria.rowIndex}>
      <th
        scope="row"
        colSpan={colSpan}
        style={{ top }}
        className={cn("sticky z-10 bg-background p-0 text-left font-normal", outer ? "h-12 py-1.5" : "h-[38px] border-b border-border/60")}
      >
        {outer ? (
          <div className="flex h-9 min-w-0 items-center gap-2 rounded-xl bg-accent/60 pr-3 pl-1.5">
            {heading}
            <span className="ml-auto flex shrink-0 items-center gap-3 font-mono text-xs">
              {r && r.overdue > 0 && <span className="text-due-overdue">{r.overdue} overdue</span>}
              {r && r.working > 0 && <span className="text-muted-foreground">{r.working} working</span>}
              {r && r.needs > 0 && (
                <span className="inline-flex items-center gap-1 text-status-awaiting">
                  <HandIcon aria-hidden className="size-3" />
                  {r.needs} needs you
                </span>
              )}
              {def?.actions}
            </span>
          </div>
        ) : (
          <div className="flex h-full min-w-0 items-center gap-2 pr-3 pl-3">
            {heading}
            {def?.actions && <span className="ml-auto flex shrink-0 items-center gap-1">{def.actions}</span>}
          </div>
        )}
      </th>
    </tr>
  );
}
