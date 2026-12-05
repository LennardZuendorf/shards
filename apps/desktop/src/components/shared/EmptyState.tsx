import type { IconComponent } from "./ShardsIcon";
import type { ReactNode } from "react";
import { cn } from "@/lib/utils";

export type EmptyArt = "tasks" | "search" | "agents" | "notes";

export interface EmptyStateProps {
  /** Small line icon used when no illustration is given. */
  icon?: IconComponent;
  /** One line illustration (chalk strokes, muted guides). */
  art?: EmptyArt;
  /** One sentence of fact. */
  title: string;
  description?: ReactNode;
  /** One real action. */
  action?: ReactNode;
  className?: string;
  /** Smaller variant for panes and popovers. */
  compact?: boolean;
  /** Kept for existing callers: every tone is neutral. */
  tone?: "brand" | "success" | "muted";
}

const GUIDE = "stroke-muted-foreground/40";

/**
 * A one-line illustration, 1.25px strokes in currentColor (chalk) over 1px muted guides. It is
 * neutral on purpose: a list that already shows a carnelian chip must not get a second accent.
 */
export function EmptyArtwork({ art, className }: { art: EmptyArt; className?: string }) {
  return (
    <svg
      data-empty-art={art}
      viewBox="0 0 160 88"
      fill="none"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden
      className={cn("h-[88px] w-40 text-foreground", className)}
    >
      <path d="M8 80H152" strokeWidth={1} className={GUIDE} />
      {art === "tasks" && (
        <g strokeWidth={1.25} stroke="currentColor">
          <rect x="28" y="14" width="104" height="22" rx="11" />
          <circle cx="42" cy="25" r="5" />
          <path d="M56 25H98" />
          <rect x="28" y="46" width="104" height="22" rx="11" strokeDasharray="2 4" className="stroke-muted-foreground/60" />
          <circle cx="42" cy="57" r="5" className="stroke-muted-foreground/60" />
        </g>
      )}
      {art === "search" && (
        <g strokeWidth={1.25} stroke="currentColor">
          <circle cx="72" cy="40" r="22" />
          <path d="M88 56L110 76" />
          <path d="M62 40H82" className="stroke-muted-foreground/60" strokeDasharray="2 4" />
        </g>
      )}
      {art === "agents" && (
        <g strokeWidth={1.25} stroke="currentColor">
          <rect x="52" y="18" width="56" height="56" rx="6" />
          <path d="M91 28L102 64 66 68 74 41Z" transform="translate(-2 -4) scale(1)" />
        </g>
      )}
      {art === "notes" && (
        <g strokeWidth={1.25} stroke="currentColor">
          <path d="M56 12H98L112 26V76H56Z" />
          <path d="M98 12V26H112" />
          <path d="M68 42H100M68 54H100" className="stroke-muted-foreground/60" />
        </g>
      )}
    </svg>
  );
}

/** Empty state: one line illustration (or icon), one sentence of fact, one real action. */
export function EmptyState({ icon: Icon, art, title, description, action, className, compact }: EmptyStateProps) {
  return (
    <div data-empty-state="" className={cn("flex flex-col items-center justify-center text-center", compact ? "gap-2 py-8" : "gap-3 py-16", className)}>
      {art ? (
        <EmptyArtwork art={art} className={compact ? "h-[56px] w-[102px]" : undefined} />
      ) : Icon ? (
        <Icon aria-hidden className={cn("text-muted-foreground", compact ? "size-5" : "size-6")} />
      ) : null}
      <div className={cn("font-medium tracking-tight text-foreground", compact ? "text-sm" : "text-base")}>{title}</div>
      {description && <div className={cn("max-w-sm text-muted-foreground", compact ? "text-xs" : "text-sm")}>{description}</div>}
      {action && <div className="mt-2 flex items-center gap-2">{action}</div>}
    </div>
  );
}
