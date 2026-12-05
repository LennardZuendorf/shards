import { ShardsGlyph, type IconComponent } from "./ShardsIcon";
import { Chip, type ChipTone } from "./Chip";
import { cn } from "@/lib/utils";
import { SESSION_LABEL } from "@/lib/status";
import type { AgentSessionState } from "@/lib/types";

/** Agent session state as a chip. Only an input request or an error takes the carnelian outline. */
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
}

/** Agent session state: working / needs you / done / error (D4). */
export function StatusBadge({ state, className, compact, label }: StatusBadgeProps) {
  const s = STYLE[state];
  const text = label ?? SESSION_LABEL[state];
  if (compact) {
    return <span title={text} className={cn("inline-flex size-2 shrink-0 rounded-full", s.dot, className)} />;
  }
  return (
    <Chip tone={s.tone} className={className}>
      {s.Icon && <s.Icon aria-hidden className="size-3" />}
      {text}
    </Chip>
  );
}
