import { cn } from "@/lib/utils";

/** Mark v4 "Block": one piece per space. Paths are fixed: no rotation, no effects. */
const PATHS = {
  notes: "M17.00 0.00A17 17 0 0 0 0.00 17.00L0.00 65.31Q0.00 67.51 2.11 66.90L39.13 56.29Q41.24 55.68 42.35 53.78L57.13 28.58Q58.24 26.68 58.24 24.48L58.24 2.20Q58.24 0.00 56.04 0.00Z",
  tasks: "M100.00 23.48Q100.00 21.28 98.44 19.72L80.28 1.56Q78.72 0.00 76.52 0.00L70.33 0.00Q68.13 0.00 68.13 2.20L68.13 23.19Q68.13 25.39 69.96 26.62L98.18 45.66Q100.00 46.89 100.00 44.69Z",
  memories: "M83.00 100.00A17 17 0 0 0 100.00 83.00L100.00 61.02Q100.00 58.82 98.18 57.59L66.61 36.30Q64.79 35.07 63.68 36.97L51.17 58.30Q50.06 60.20 50.95 62.21L66.88 97.99Q67.78 100.00 69.98 100.00Z",
  scratch: "M0.00 83.00A17 17 0 0 0 17.00 100.00L54.75 100.00Q56.95 100.00 56.06 97.99L42.63 67.84Q41.74 65.83 39.62 66.43L2.11 77.19Q0.00 77.80 0.00 80.00Z",
} as const;
/** Wider gaps, so the pieces stay apart at 24px and below. */
const PATHS_SMALL = {
  notes: "M17.00 0.00A17 17 0 0 0 0.00 17.00L0.00 62.86Q0.00 65.26 2.31 64.60L37.01 54.65Q39.32 53.99 40.53 51.92L55.11 27.05Q56.32 24.98 56.32 22.58L56.32 2.40Q56.32 0.00 53.92 0.00Z",
  tasks: "M100.00 23.31Q100.00 20.91 98.30 19.21L80.79 1.70Q79.09 0.00 76.69 0.00L73.66 0.00Q71.26 0.00 71.26 2.40L71.26 20.64Q71.26 23.04 73.25 24.38L98.01 41.08Q100.00 42.42 100.00 40.02Z",
  memories: "M83.00 100.00A17 17 0 0 0 100.00 83.00L100.00 62.85Q100.00 60.45 98.01 59.10L68.20 39.00Q66.21 37.66 65.00 39.73L53.85 58.74Q52.64 60.81 53.62 63.00L69.11 97.81Q70.09 100.00 72.49 100.00Z",
  scratch: "M0.00 83.00A17 17 0 0 0 17.00 100.00L51.33 100.00Q53.73 100.00 52.75 97.81L41.05 71.51Q40.07 69.32 37.76 69.98L2.31 80.14Q0.00 80.81 0.00 83.21Z",
} as const;

export type ShardsLogoVariant = "full" | "mono";

/** The Shards mark. Only the tasks piece is carnelian; `mono` paints every piece in currentColor. */
export function ShardsLogo({
  className,
  variant = "full",
  size = 24,
}: {
  className?: string;
  variant?: ShardsLogoVariant;
  size?: number;
}) {
  const p = size <= 24 ? PATHS_SMALL : PATHS;
  const mono = variant === "mono";
  return (
    <svg viewBox="0 0 100 100" width={size} height={size} aria-hidden className={cn("shrink-0 text-foreground", className)}>
      <path d={p.notes} fill={mono ? "currentColor" : "var(--sh-mark-1)"} />
      <path d={p.tasks} fill={mono ? "currentColor" : "var(--sh-mark-accent)"} />
      <path d={p.memories} fill={mono ? "currentColor" : "var(--sh-mark-2)"} />
      <path d={p.scratch} fill={mono ? "currentColor" : "var(--sh-mark-3)"} />
    </svg>
  );
}
