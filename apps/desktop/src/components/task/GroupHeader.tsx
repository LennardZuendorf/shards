/**
 * A group header of the task list (ttv/11). One level of grouping keeps the list's header as it
 * was (`flat`). With several levels the outermost is an inset pill with a count (`pill`) and the
 * levels under it are subtler headers with a mono count (`sub`, then `subsub`, indented a step each).
 */
import { ChevronRightIcon } from "lucide-react";
import type { ReactNode } from "react";
import { cn } from "@/lib/utils";
import type { GroupHeaderTier } from "./group-tier";

export interface GroupHeaderProps {
  tier: GroupHeaderTier;
  title: ReactNode;
  /** Plain-text name for assistive technology, the whole path for a nested group. */
  name: string;
  count: number;
  collapsible: boolean;
  collapsed: boolean;
  onToggle: () => void;
  dim?: boolean;
  tone?: "default" | "danger";
  actions?: ReactNode;
}

const ROOT: Record<GroupHeaderTier, string> = {
  flat: "h-11 gap-2 border-b border-border/80 pr-2",
  pill: "h-(--task-gh1-pill-h) gap-2.5 rounded-xl bg-surface-header pr-4 pl-2.5",
  sub: "h-[34px] gap-2 pr-2 pl-3.5",
  subsub: "h-[34px] gap-2 pr-2 pl-7",
};

const TITLE: Record<GroupHeaderTier, string> = {
  flat: "text-[14px] font-semibold tracking-tight",
  pill: "text-[14px] font-semibold tracking-tight",
  sub: "font-mono text-xs font-medium tracking-[0.04em] uppercase",
  subsub: "font-mono text-xs font-medium tracking-[0.04em] text-muted-foreground uppercase",
};

const CHEVRON: Record<GroupHeaderTier, string> = {
  flat: "-ml-6 opacity-35 group-hover/gh:opacity-100",
  pill: "",
  sub: "opacity-60 group-hover/gh:opacity-100",
  subsub: "opacity-60 group-hover/gh:opacity-100",
};

export function GroupHeader({ tier, title, name, count, collapsible, collapsed, onToggle, dim, tone, actions }: GroupHeaderProps) {
  const Heading = tier === "sub" ? "h3" : tier === "subsub" ? "h4" : "h2";
  return (
    <header className={cn("group/gh flex items-center", ROOT[tier])} data-group-tier={tier}>
      {collapsible ? (
        <button
          type="button"
          onClick={onToggle}
          aria-expanded={!collapsed}
          aria-label={`${collapsed ? "Expand" : "Collapse"} ${name}`}
          className={cn(
            "inline-flex size-5 shrink-0 items-center justify-center rounded text-muted-foreground/70 transition-opacity hover:bg-foreground/[0.06] hover:text-foreground focus-visible:opacity-100",
            CHEVRON[tier],
          )}
        >
          <ChevronRightIcon className={cn("size-3.5 transition-transform duration-150", !collapsed && "rotate-90")} />
        </button>
      ) : null}
      <Heading
        onClick={collapsible ? onToggle : undefined}
        className={cn(
          "min-w-0 truncate",
          TITLE[tier],
          collapsible && "cursor-pointer select-none",
          dim && "font-medium text-muted-foreground",
          tone === "danger" && "text-due-overdue",
        )}
      >
        {title}
      </Heading>
      {count > 0 && <span className={cn("text-xs text-muted-foreground tabular-nums", (tier === "sub" || tier === "subsub") && "font-mono")}>{count}</span>}
      <div className="ml-auto flex items-center gap-1">{actions}</div>
    </header>
  );
}
