import { cn } from "@/lib/utils";

/** Mark R7.1 worn shard. Paths are fixed: no rotation, recolour or effects. */
const BODY = "M70.0 2.0L73.5 13.2Q67.6 31.2 82.8 42.6L92.0 72.0L12.0 96.0L26.0 44.0L70.0 2.0Z";
const FLAKE = "M85.9 9.3Q80.0 27.3 95.2 38.7L100.6 19.2Z";

export type ShardsLogoVariant = "line" | "solid";

/**
 * The Shards mark. `line` is for 24px and up; `solid` for 16-20px where a
 * hairline would vanish. The flake is the only carnelian part.
 */
export function ShardsLogo({
  className,
  variant = "line",
  size = 24,
}: {
  className?: string;
  variant?: ShardsLogoVariant;
  size?: number;
}) {
  const solid = variant === "solid";
  const line = (1.5 * 108) / size;
  return (
    <svg
      viewBox="0 -4 108 108"
      width={size}
      height={size}
      aria-hidden
      className={cn("shrink-0 text-foreground", className)}
    >
      <path
        d={BODY}
        fill={solid ? "currentColor" : "none"}
        stroke="currentColor"
        strokeWidth={solid ? 7 : line}
        strokeLinejoin="round"
      />
      <path
        d={FLAKE}
        className="fill-carnelian stroke-carnelian"
        strokeWidth={solid ? 4 : line}
        strokeLinejoin="round"
      />
    </svg>
  );
}
