import { ShardsGlyph, type IconComponent } from "./ShardsIcon";
import type { ChipTone } from "./Chip";
import { cn } from "@/lib/utils";
import { SESSION_LABEL } from "@/lib/status";
import type { AgentSessionState } from "@/lib/types";

/** Agent session state in words. Only an input request or an error is carnelian: a dot and the words. */
const STYLE: Record<AgentSessionState, { tone: ChipTone; dot: string; Icon: IconComponent | null }> = {
  queued: { tone: "muted", dot: "bg-muted-foreground/60", Icon: null },
  working: { tone: "default", dot: "bg-foreground", Icon: null },
  awaiting: { tone: "needs", dot: "bg-carnelian", Icon: null },
  done: { tone: "muted", dot: "bg-muted-foreground", Icon: ShardsGlyph.done },
  error: { tone: "needs", dot: "bg-carnelian", Icon: null },
  idle: { tone: "muted", dot: "bg-muted-foreground/60", Icon: null },
};

export interface StatusBadgeProps {
  state: AgentSessionState;
  className?: string;
  /** Dot only (dense rows). */
  compact?: boolean;
  label?: string;
  /** Needs-you or error said in muted text: another place in the view carries the signal. */
  quiet?: boolean;
}

/** Agent session state: working / needs you / done / error (D4). */
export function StatusBadge({ state, className, compact, label, quiet }: StatusBadgeProps) {
  const s = STYLE[state];
  const text = label ?? SESSION_LABEL[state];
  if (compact) {
    const dot = quiet && s.tone === "needs" ? "bg-muted-foreground/60" : s.dot;
    return <span title={text} className={cn("inline-flex size-2 shrink-0 rounded-full", dot, className)} />;
  }
  const needs = s.tone === "needs" && !quiet;
  return (
    <span className={cn("inline-flex items-center gap-1.5 text-[13px] whitespace-nowrap", needs ? "text-carnelian" : "text-muted-foreground", className)}>
      {needs && <span aria-hidden className="size-1.5 rounded-full bg-carnelian" />}
      {s.Icon && <s.Icon aria-hidden className="size-3" />}
      {text.toLowerCase()}
    </span>
  );
}
