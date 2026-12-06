import { cn } from "@/lib/utils";
import { harnessBadge } from "./harness";

/** Which harness (and session) holds a claim. Plain text only; no link in v1. */
export function HarnessChip({ task, className }: { task: Parameters<typeof harnessBadge>[0]; className?: string }) {
  const b = harnessBadge(task);
  if (!b) return null;
  return (
    <span
      data-testid="harness-chip"
      title={`${b.slug}${b.label ? ` · ${b.label}` : ""}${b.sessionShort ? ` · ${b.sessionShort}` : ""}${b.selfReported ? " · self-reported" : ""}`}
      className={cn("inline-flex min-w-0 max-w-full items-center gap-1 text-xs whitespace-nowrap text-muted-foreground", className)}
    >
      <span aria-hidden className="inline-flex h-4 shrink-0 items-center rounded bg-secondary px-1 font-mono text-[10px] leading-none font-medium text-foreground">
        {b.icon}
      </span>
      <span className="sr-only">{b.slug}</span>
      {b.label && <span className="min-w-0 max-w-32 truncate">{b.label}</span>}
      {b.sessionShort && <span className="shrink-0 font-mono">{b.sessionShort}</span>}
      {b.selfReported && <span className="shrink-0 text-muted-foreground/60 italic">self-reported</span>}
    </span>
  );
}
