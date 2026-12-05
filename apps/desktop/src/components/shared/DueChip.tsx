import { TargetIcon } from "lucide-react";
import { ShardsGlyph } from "./ShardsIcon";
import { differenceInCalendarDays } from "date-fns";
import { cn } from "@/lib/utils";
import { dueLabel, dueTone, dueToneClass, isOverdue, parseDue, relativeDayLabel } from "@/lib/dates";
import { describeRecur } from "@/lib/recur";
import type { RecurFrom } from "@/lib/types";
import { useNow } from "@/lib/now";

export interface DueChipProps {
  due: string | null | undefined;
  recur?: string | null;
  recurFrom?: RecurFrom | null;
  /** Reference time (tests / stable renders). */
  now?: Date;
  className?: string;
  /** Pill spacing and a neutral fill instead of bare text. */
  variant?: "text" | "pill";
}

/**
 * Due date chip: overdue, today and tomorrow neutral foreground beside the due icon, later dates muted (no carnelian).
 * A repeat icon replaces the calendar for recurring tasks (tooltip = rule description).
 */
export function DueChip({ due, recur, recurFrom, now, className, variant = "text" }: DueChipProps) {
  const clock = useNow();
  const p = parseDue(due);
  if (!p) return null;
  const at = now ?? clock;
  const tone = dueTone(due, at) ?? "later";
  const Icon = recur ? ShardsGlyph.recur : ShardsGlyph.due;
  const title = [p.hasTime ? due?.replace("T", " ") : due, recur ? describeRecur(recur, recurFrom) : null].filter(Boolean).join(" · ");
  return (
    <span
      title={title}
      className={cn(
        "inline-flex items-center gap-1 font-mono text-xs whitespace-nowrap tabular-nums",
        dueToneClass(tone),
        variant === "pill" && "rounded-full border border-(--sh-line-strong) px-2 py-0.5",
        className,
      )}
    >
      <Icon className="size-3 shrink-0" />
      <span>{dueLabel(due, at)}</span>
    </span>
  );
}

/**
 * Deadline chip (`{…}` in quick add): an outlined target glyph, so it reads as a second, harder
 * date beside the due chip. Chalk once past or within two days; muted otherwise (no carnelian).
 */
export function DeadlineChip({ deadline, now, className }: { deadline: string | null | undefined; now?: Date; className?: string }) {
  const clock = useNow();
  const p = parseDue(deadline);
  if (!p) return null;
  const at = now ?? clock;
  const tone = isOverdue(deadline, at)
    ? "text-foreground ring-(--sh-line-strong)"
    : differenceInCalendarDays(p.date, at) <= 2
      ? "text-foreground ring-(--sh-line-strong)"
      : "text-muted-foreground ring-(--sh-line-strong)";
  return (
    <span
      title={`Deadline ${deadline}`}
      className={cn(
        "inline-flex items-center gap-1 rounded-full px-2 py-0.5 font-mono text-xs whitespace-nowrap ring-1 ring-inset",
        tone,
        className,
      )}
    >
      <TargetIcon className="size-3 shrink-0" />
      <span>{relativeDayLabel(p.date, at)}</span>
    </span>
  );
}
