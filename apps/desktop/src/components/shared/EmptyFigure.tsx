import { HairlineFigure, type HairlineName } from "./HairlineFigure";
import { cn } from "@/lib/utils";

export interface FigureSpec {
  name: HairlineName;
  /** Accessible name. */
  label: string;
}

/** The same card as the static art, holding a hairline figure and the mono field caption. Loaded lazily by EmptyState. */
export default function EmptyFigure({ figure, caption, className }: { figure: FigureSpec; caption: string; className?: string }) {
  return (
    <div className={cn("flex w-[268px] max-w-full flex-col items-center gap-1 rounded-[28px] border border-(--sh-line) bg-card px-6 pt-4 pb-3 text-foreground", className)}>
      <HairlineFigure name={figure.name} label={figure.label} decorative={figure.name !== "riffle"} className="max-w-[220px]" />
      <div data-empty-caption="" className="font-mono text-xs text-muted-foreground">
        {caption}
      </div>
    </div>
  );
}
