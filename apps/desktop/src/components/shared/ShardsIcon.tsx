import type { ComponentType } from "react";
import { PROJECT_SHARDS, SHARDS_ICONS, type IconShape, type ProjectIcon, type ShardsIconName } from "@/lib/shards-icons";
import { cn } from "@/lib/utils";

export type ShardsIconSize = 16 | 20 | 24;

function Shape({ shape }: { shape: IconShape }) {
  const className = shape.acc ? "stroke-carnelian" : undefined;
  switch (shape.tag) {
    case "circle":
      return <circle {...shape.attrs} className={className} />;
    case "rect":
      return <rect {...shape.attrs} className={className} />;
    case "path":
      return <path {...shape.attrs} className={className} />;
  }
}

/**
 * A Shards domain icon. Decorative (aria-hidden) unless `aria-label` is given.
 * Sizes: 16 in rows and nav, 20 in toolbars, 24 in empty states.
 */
export function ShardsIcon({
  name,
  size = 16,
  className,
  "aria-label": ariaLabel,
}: {
  name: ShardsIconName;
  size?: ShardsIconSize;
  className?: string;
  "aria-label"?: string;
}) {
  const shapes: readonly IconShape[] = SHARDS_ICONS[name];
  return (
    <svg
      viewBox="0 0 24 24"
      width={size}
      height={size}
      fill="none"
      stroke="currentColor"
      strokeWidth={1.5}
      strokeLinecap="round"
      strokeLinejoin="round"
      data-icon={name}
      className={cn("shrink-0", className)}
      {...(ariaLabel ? { role: "img", "aria-label": ariaLabel } : { "aria-hidden": true })}
    >
      {shapes.map((shape, i) => (
        <Shape key={i} shape={shape} />
      ))}
    </svg>
  );
}

/** One of the eight project shard icons (neutral, `currentColor`); decorative unless labelled. */
export function ProjectShardIcon({
  name,
  size = 16,
  className,
  "aria-label": ariaLabel,
}: {
  name: ProjectIcon;
  size?: 14 | 16 | 20 | 24;
  className?: string;
  "aria-label"?: string;
}) {
  return (
    <svg
      viewBox="0 0 24 24"
      width={size}
      height={size}
      fill="none"
      stroke="currentColor"
      strokeWidth={1.5}
      strokeLinecap="round"
      strokeLinejoin="round"
      data-shard={name}
      className={cn("shrink-0", className)}
      {...(ariaLabel ? { role: "img", "aria-label": ariaLabel } : { "aria-hidden": true })}
    >
      {PROJECT_SHARDS[name].map((shape, i) => (
        <Shape key={i} shape={shape} />
      ))}
    </svg>
  );
}

export function SavedViewIcon({ icon, className }: { icon?: ProjectIcon | null; className?: string }) {
  return icon
    ? <ProjectShardIcon name={icon} className={className} />
    : <ShardsIcon name="view" className={className} />;
}

/** Props accepted by icon components that can stand in for a lucide icon. */
export type GlyphProps = { className?: string; "aria-hidden"?: boolean | "true" | "false"; "aria-label"?: string };
export type GlyphComponent = (props: GlyphProps) => React.JSX.Element;
/** Any icon component sized and tinted through `className`: a lucide icon or a Shards glyph. */
export type IconComponent = ComponentType<GlyphProps>;

function makeGlyph(name: ShardsIconName): GlyphComponent {
  const Glyph: GlyphComponent = ({ className, "aria-label": label }) => <ShardsIcon name={name} className={className} aria-label={label} />;
  return Glyph;
}

/**
 * Icon components by domain name, drop-in for places that take a lucide-style
 * `Icon` component prop (they size through `className`, 16px by default).
 */
export const ShardsGlyph = Object.fromEntries(
  (Object.keys(SHARDS_ICONS) as ShardsIconName[]).map((name) => [name, makeGlyph(name)]),
) as Record<ShardsIconName, GlyphComponent>;
