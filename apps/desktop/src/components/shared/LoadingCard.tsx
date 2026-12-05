import { HairlineFigure, type HairlineName } from "./HairlineFigure";
import { cn } from "@/lib/utils";

export interface LoadingCardProps {
  figure: HairlineName;
  /** Accessible name of the wait, e.g. "Loading tasks". */
  label: string;
  /** One factual mono line naming the real operation, e.g. `reading tasks/`. */
  caption: string;
  /** Loop while the load is pending; false draws the figure at rest. */
  pending: boolean;
  className?: string;
}

/** The delayed loading card: same card as the empty states, the figure looping while pending. Loaded lazily by LoadingFigure. */
export default function LoadingCard({ figure, label, caption, pending, className }: LoadingCardProps) {
  return (
    <div role="status" aria-label={label} data-loading-figure={figure} className={cn("mx-auto flex w-[268px] max-w-full flex-col items-center gap-1 rounded-[28px] border border-(--sh-line) bg-card px-6 pt-4 pb-3 text-foreground", className)}>
      <HairlineFigure name={figure} label={label} decorative play={pending} className="max-w-[220px]" />
      <div data-loading-caption="" className="font-mono text-xs text-muted-foreground">
        {caption}
      </div>
    </div>
  );
}
