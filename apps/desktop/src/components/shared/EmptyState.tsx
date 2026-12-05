import type { IconComponent } from "./ShardsIcon";
import { lazy, Suspense, useId, type ReactNode } from "react";
import { FIGURES } from "./empty-figures";
import { cn } from "@/lib/utils";

const EMPTY_ARTS = ["tasks", "inbox", "today", "waiting", "completed", "agents", "notes", "memories", "scratch", "search", "filters", "project"] as const;
export type EmptyArt = (typeof EMPTY_ARTS)[number];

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

/** Loaded on demand with the hairline engine, so the main bundle stays free of it. */
const EmptyFigure = lazy(() => import("./EmptyFigure"));

const GUIDE = "stroke-muted-foreground/45";
const SOFT = "stroke-muted-foreground/70";

/** The 24-grid Shards glyph paths the art scales up (same geometry as ShardsIcon). */
const SHARD = "M15 3.5 19.5 19 5 20.5 8 9.5Z";
const BOOKMARK = "M7 3.5h10a1 1 0 0 1 1 1v16l-6-4-6 4v-16a1 1 0 0 1 1-1z";
const DIAMOND = "M12 3.5l8.5 8.5-8.5 8.5L3.5 12z";
const PENCIL = "M4 20l1-4L16 5l3 3L8 19z M14 7l3 3";

/** A glyph scaled up from the 24 grid; strokes stay 1.25px because of non-scaling-stroke. */
function Glyph({ d, x, y, s, className }: { d: string; x: number; y: number; s: number; className?: string }) {
  return (
    <g transform={`translate(${x} ${y}) scale(${s})`}>
      <path d={d} className={className} />
    </g>
  );
}

/** Contour lines: muted, dashed rings that give a flat object some depth without fill. */
function Contours({ cx, cy, radii }: { cx: number; cy: number; radii: number[] }) {
  return (
    <g strokeWidth={1} className={GUIDE} strokeDasharray="2 5">
      {radii.map((r) => (
        <circle key={r} cx={cx} cy={cy} r={r} />
      ))}
    </g>
  );
}

/** Diagonal hatching over a box (a muted field); `clip` names a clipPath that bounds it. */
function Hatch({ x, y, w, h, clip }: { x: number; y: number; w: number; h: number; clip: string }) {
  const lines: string[] = [];
  for (let i = 0; i <= w + h; i += 8) lines.push(`M${x + i} ${y + h}L${x + i - h} ${y}`);
  return <path d={lines.join("")} strokeWidth={1} className={GUIDE} clipPath={`url(#${clip})`} />;
}

/** One mono label per drawing, using a real field name. */
function FieldLabel({ children }: { children: string }) {
  return (
    <text x="120" y="112" textAnchor="middle" fontSize="12" stroke="none" className="fill-muted-foreground font-mono">
      {children}
    </text>
  );
}

const LABEL: Record<EmptyArt, string> = {
  tasks: "status: open",
  inbox: "project: -",
  today: "status: ready",
  waiting: "status: blocked",
  completed: "status: done",
  agents: "claimed_by: -",
  notes: "title: -",
  memories: "importance: -",
  scratch: "owner: -",
  search: "query: -",
  filters: "filter: -",
  project: "project: -",
};

/**
 * One-line illustrations, 1.25px strokes in currentColor (chalk) over 1px muted guides and
 * contour lines. Each shows a product state with a mono field label. They are static (no
 * animation, so prefers-reduced-motion needs nothing), decorative (aria-hidden, text stays
 * selectable) and carry no carnelian: lists that already show a needs-you chip must not get a
 * second accent, and a lone accent here would break the one-per-screen budget.
 */
export function EmptyArtwork({ art, className }: { art: EmptyArt; className?: string }) {
  const clip = `${useId().replace(/:/g, "")}-lens`;
  return (
    <div className={cn("rounded-[28px] border border-(--sh-line) bg-card px-6 pt-4 pb-3 text-foreground", className)}>
      <svg
        data-empty-art={art}
        viewBox="0 0 240 120"
        fill="none"
        strokeLinecap="round"
        strokeLinejoin="round"
        aria-hidden
        className="block h-auto w-60 max-w-full [&_*]:[vector-effect:non-scaling-stroke]"
      >
        <path d="M24 96H216" strokeWidth={1} className={GUIDE} />
        <g strokeWidth={1.25} stroke="currentColor">
          {art === "tasks" && (
            <>
              <Contours cx={120} cy={52} radii={[28, 40]} />
              <path d="M28 52H78M162 52H212" strokeWidth={1} className={GUIDE} />
              <circle cx="120" cy="52" r="18" />
            </>
          )}
          {art === "inbox" && (
            <>
              <path d="M56 56H92L100 72H140L148 56H184V92H56Z" />
              <path d="M56 56L72 30M184 56L168 30" strokeWidth={1} className={GUIDE} />
              <Glyph d={SHARD} x={96} y={28} s={1.3} className={SOFT} />
              <Glyph d={SHARD} x={120} y={22} s={1.3} className={SOFT} />
            </>
          )}
          {art === "today" && (
            <>
              <rect x="82" y="12" width="76" height="76" rx="10" />
              <path d="M82 32H158M102 6V18M138 6V18" />
              <Contours cx={120} cy={60} radii={[24]} />
              <circle cx="120" cy="60" r="12" />
              <path d="M117 55.5V64.5L124.5 60Z" />
            </>
          )}
          {art === "waiting" && (
            <>
              <Contours cx={92} cy={52} radii={[26, 36]} />
              <circle cx="92" cy="52" r="16" />
              <path d="M110 52H130" strokeWidth={1} className={SOFT} strokeDasharray="2 4" />
              <rect x="132" y="20" width="12" height="64" rx="4" />
              <path d="M138 28V76" strokeWidth={1} className={GUIDE} />
            </>
          )}
          {art === "completed" && (
            <>
              <Contours cx={120} cy={52} radii={[28, 40]} />
              <circle cx="120" cy="52" r="18" />
              <path d="M111 52.5L117.5 59L129.5 45" />
            </>
          )}
          {art === "agents" && (
            <>
              <rect x="92" y="18" width="56" height="56" rx="6" />
              <Contours cx={120} cy={46} radii={[44]} />
              <Glyph d={SHARD} x={99} y={25} s={1.75} />
            </>
          )}
          {art === "notes" && (
            <>
              <path d="M90 10H132L152 30V90H90Z" />
              <path d="M132 10V30H152" />
              <path d="M102 46Q121 40 140 46M102 56Q121 50 140 56M102 66Q121 60 140 66M102 76Q121 70 140 76" strokeWidth={1} className={SOFT} />
            </>
          )}
          {art === "memories" && (
            <>
              <Contours cx={120} cy={48} radii={[34, 46]} />
              <Glyph d={BOOKMARK} x={90} y={14} s={2.5} />
            </>
          )}
          {art === "scratch" && (
            <>
              <defs>
                <clipPath id={clip}>
                  <rect x="60" y="56" width="120" height="32" />
                </clipPath>
              </defs>
              <Hatch x={60} y={56} w={120} h={32} clip={clip} />
              <path d="M70 78Q92 56 116 70T170 60" />
              <Glyph d={PENCIL} x={134} y={22} s={2} />
            </>
          )}
          {art === "search" && (
            <>
              <defs>
                <clipPath id={clip}>
                  <path clipRule="evenodd" d="M62 14H178V86H62Z M112 46m-22 0a22 22 0 1 0 44 0a22 22 0 1 0-44 0Z" />
                </clipPath>
              </defs>
              <Hatch x={62} y={14} w={116} h={72} clip={clip} />
              <circle cx="112" cy="46" r="22" />
              <path d="M128 62L146 80" />
            </>
          )}
          {art === "filters" && (
            <>
              <Glyph d={SHARD} x={104} y={22} s={2.2} className={SOFT} />
              <path d="M84 40V28a8 8 0 0 1 8-8H104M136 20H148a8 8 0 0 1 8 8V40M156 62V74a8 8 0 0 1-8 8H136M104 82H92a8 8 0 0 1-8-8V62" />
            </>
          )}
          {art === "project" && (
            <>
              <Contours cx={120} cy={50} radii={[34, 46]} />
              <Glyph d={DIAMOND} x={94} y={24} s={2.2} />
            </>
          )}
        </g>
        <FieldLabel>{LABEL[art]}</FieldLabel>
      </svg>
    </div>
  );
}

/** The static art renders at once; a hairline figure replaces it where one fits, once its chunk has loaded. */
function ArtOrFigure({ art, compact }: { art: EmptyArt; compact?: boolean }) {
  const cls = compact ? "w-48 px-4 pt-3 pb-2" : undefined;
  const figure = FIGURES[art];
  const fallback = <EmptyArtwork art={art} className={cls} />;
  if (!figure) return fallback;
  return (
    <Suspense fallback={fallback}>
      <EmptyFigure figure={figure} caption={LABEL[art]} className={cls} />
    </Suspense>
  );
}

/** Empty state: one line illustration (or icon), one sentence of fact, one real action. */
export function EmptyState({ icon: Icon, art, title, description, action, className, compact }: EmptyStateProps) {
  return (
    <div data-empty-state="" className={cn("flex flex-col items-center justify-center text-center", compact ? "gap-2 py-8" : "gap-3 py-16", className)}>
      {art ? (
        <ArtOrFigure art={art} compact={compact} />
      ) : Icon ? (
        <Icon aria-hidden className={cn("text-muted-foreground", compact ? "size-5" : "size-6")} />
      ) : null}
      <div className={cn("font-medium tracking-tight text-foreground", compact ? "text-sm" : "text-base")}>{title}</div>
      {description && <div className={cn("max-w-sm text-muted-foreground", compact ? "text-xs" : "text-sm")}>{description}</div>}
      {action && <div className="mt-2 flex items-center gap-2">{action}</div>}
    </div>
  );
}
