import type { ReactNode } from "react";
import { cn } from "@/lib/utils";

export type ChipTone = "default" | "muted" | "needs";

export interface ChipProps {
  tone?: ChipTone;
  children: ReactNode;
  className?: string;
  title?: string;
}

const TONE: Record<ChipTone, string> = {
  default: "border-(--sh-line-strong) text-foreground",
  muted: "border-(--sh-line-strong) text-muted-foreground",
  // The only accent in a list: a carnelian outline with a dot.
  needs: "border-carnelian text-carnelian",
};

/** Brand v3 chip: lowercase mono 12, pill, 1px line-strong border; "needs you" is a carnelian outline with a dot. */
export function Chip({ tone = "default", children, className, title }: ChipProps) {
  return (
    <span
      data-chip={tone}
      title={title}
      className={cn("inline-flex h-5 max-w-40 items-center gap-1 rounded-full border px-2 font-mono text-xs leading-none whitespace-nowrap lowercase", TONE[tone], className)}
    >
      {tone === "needs" && <span aria-hidden className="size-1.5 shrink-0 rounded-full bg-current" />}
      {children}
    </span>
  );
}
