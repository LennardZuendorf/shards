import { TargetIcon, TriangleAlertIcon } from "lucide-react";
import { ShardsGlyph } from "./ShardsIcon";
import { differenceInCalendarDays } from "date-fns";
import { cn } from "@/lib/utils";
import { dueLabel, dueTone, dueToneClass, isOverdue, parseDue, relativeDayLabel } from "@/lib/dates";
import { describeRecur } from "@/lib/recur";
import type { RecurFrom } from "@/lib/types";
import { useNow } from "@/lib/now";

export interface DueChipProps {
  due: string | null | undefined;
  inactive?: boolean;
  /** Overdue said in muted text: another place in the view carries the signal. */
  quiet?: boolean;
  recur?: string | null;
  recurFrom?: RecurFrom | null;
  /** Reference time (tests / stable renders). */
  now?: Date;
  className?: string;
  /** `pill` adds spacing and a neutral edge; `plain` is the date in words with no leading icon. */
  variant?: "text" | "pill" | "plain";
}

/**
 * Due date chip: overdue uses the warning foreground; later dates remain muted.
 * A repeat icon replaces the calendar for recurring tasks (tooltip = rule description).
 */
export function DueChip({ due, inactive = false, quiet = false, recur, recurFrom, now, className, variant = "text" }: DueChipProps) {
  const clock = useNow();
  const p = parseDue(due);
  if (!p) return null;
  const at = now ?? clock;
  const tone = dueTone(due, at) ?? "later";
  const Icon = recur ? ShardsGlyph.recur : ShardsGlyph.due;
  const overdue = tone === "overdue" && !inactive;
  const detail = [p.hasTime ? due?.replace("T", " ") : due, recur ? describeRecur(recur, recurFrom) : null].filter(Boolean).join(" · ");
  const title = overdue ? `Overdue ${detail}` : detail;
  return (
    <span
      title={title}
      className={cn(
        "inline-flex items-center gap-1 font-mono text-xs whitespace-nowrap tabular-nums",
        // Narrowed, the date gives way and the repeat mark stays.
        variant === "plain" && "max-w-full",
        (inactive || quiet) && tone === "overdue" ? "text-muted-foreground" : dueToneClass(tone),
        variant === "pill" && "rounded-full border border-(--sh-line-strong) px-2 py-0.5",
        className,
      )}
    >
      {overdue && variant !== "plain" && <TriangleAlertIcon aria-hidden="true" className="size-3 shrink-0" />}
      {variant !== "plain" && <Icon className="size-3 shrink-0" />}
      {overdue && <span className="sr-only">Overdue </span>}
      <span className={cn(variant === "plain" && "truncate")}>{dueLabel(due, at)}</span>
      {recur && variant === "plain" && <Icon aria-hidden className="size-3 shrink-0" />}
    </span>
  );
}

/**
 * Deadline chip (`{…}` in quick add): an outlined target glyph, so it reads as a second, harder
 * date beside the due chip. Overdue uses the warning foreground; upcoming dates stay neutral.
 */
export function DeadlineChip({ deadline, now, className, inactive = false, quiet = false, plain = false }: { deadline: string | null | undefined; now?: Date; className?: string; inactive?: boolean; quiet?: boolean; plain?: boolean }) {
  const clock = useNow();
  const p = parseDue(deadline);
  if (!p) return null;
  const at = now ?? clock;
  const overdue = isOverdue(deadline, at) && !inactive;
  const tone = (inactive || quiet) && isOverdue(deadline, at)
    ? "text-muted-foreground ring-(--sh-line-strong)"
    : isOverdue(deadline, at)
    ? "text-due-overdue ring-(--sh-line-strong)"
    : differenceInCalendarDays(p.date, at) <= 2
      ? "text-foreground ring-(--sh-line-strong)"
      : "text-muted-foreground ring-(--sh-line-strong)";
  return (
    <span
      title={`${overdue ? "Overdue " : ""}Deadline ${deadline}`}
      className={cn(
        "inline-flex items-center gap-1 font-mono text-xs whitespace-nowrap",
        !plain && "rounded-full px-2 py-0.5 ring-1 ring-inset",
        tone,
        className,
      )}
    >
      {overdue && !plain && <TriangleAlertIcon aria-hidden="true" className="size-3 shrink-0" />}
      {!plain && <TargetIcon className="size-3 shrink-0" />}
      {overdue && <span className="sr-only">Overdue </span>}
      <span>{relativeDayLabel(p.date, at)}</span>
    </span>
  );
}
