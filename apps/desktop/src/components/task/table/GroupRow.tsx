/** A Table group row (ttv/15): a sticky row header; level 1 is an inset pill with roll-ups. */
import { ChevronRightIcon } from "lucide-react";
import { ShardsGlyph } from "@/components/shared/ShardsIcon";
import type { ReactNode, Ref } from "react";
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
  /** Set on a windowed table, which measures its rows. */
  ref?: Ref<HTMLTableRowElement>;
  index?: number;
}

export function GroupRow({ row, colSpan, level, top, aria, onToggle, ref, index }: GroupRowProps) {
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
      <span className={cn("min-w-0 truncate", outer ? "text-[14.5px] font-semibold tracking-tight" : "text-[13.5px] font-medium", def?.dim && "font-medium text-muted-foreground")}>{title}</span>
      {g.count > 0 && <span className="shrink-0 font-mono text-xs text-muted-foreground tabular-nums">{g.count}</span>}
    </>
  );
  return (
    <tr ref={ref} data-index={index} data-group-row={g.key} aria-level={aria.level} aria-expanded={aria.level !== undefined && collapsible ? !row.collapsed : undefined} aria-rowindex={aria.rowIndex}>
      <th
        scope="row"
        colSpan={colSpan}
        style={{ top }}
        className={cn("sticky z-10 bg-card p-0 text-left font-normal", outer ? "h-(--task-gh1-h) py-1.5" : "h-(--task-gh2-h) border-b border-border/60")}
      >
        {outer ? (
          <div className="sticky left-0 flex h-(--task-gh1-pill-h) max-w-[100cqw] min-w-0 items-center gap-2.5 rounded-xl bg-card pr-4 pl-2.5">
            {heading}
            <span className="ml-auto flex shrink-0 items-center gap-4 font-mono text-xs">
              <span className="hidden items-center gap-4 @[30rem]/tt:flex">
                {r && r.overdue > 0 && (
                  <span className="inline-flex items-center gap-1.5 text-muted-foreground">
                    <span aria-hidden className="size-1.5 rounded-full bg-current" />
                    {r.overdue} overdue
                  </span>
                )}
                {r && r.working > 0 && (
                  <span className="inline-flex items-center gap-1.5 text-muted-foreground">
                    <span aria-hidden className="size-1 rounded-full bg-current" />
                    {r.working} working
                  </span>
                )}
                {r && r.needs > 0 && (
                  <span className="inline-flex items-center gap-1 text-muted-foreground">
                    <ShardsGlyph.waiting aria-hidden className="size-3" />
                    {r.needs} needs you
                  </span>
                )}
              </span>
              {def?.actions}
            </span>
          </div>
        ) : (
          <div className="sticky left-0 flex h-full max-w-[100cqw] min-w-0 items-center gap-2.5 pr-3 pl-4">
            {heading}
            {def?.actions && <span className="ml-auto flex shrink-0 items-center gap-1">{def.actions}</span>}
          </div>
        )}
      </th>
    </tr>
  );
}
