import { lazy, Suspense, useEffect, useState, type ReactNode } from "react";
import type { HairlineName } from "./HairlineFigure";

const LoadingCard = lazy(() => import("./LoadingCard"));

/** A wait shorter than this shows only the fallback (skeleton rows or nothing): no flash. */
export const LOADING_FIGURE_DELAY_MS = 400;

export interface LoadingFigureProps {
  figure: HairlineName;
  label: string;
  caption: string;
  /** Shown before the delay and while the figure's chunk loads (skeleton rows for lists; nothing by default). */
  fallback?: ReactNode;
  /** Loop only while a load is pending; false (e.g. offline) draws the figure at rest. */
  pending?: boolean;
  /** Override the 400 ms delay (0 for a state that is already known to be long). */
  delay?: number;
  className?: string;
}

/**
 * The loading state of a view: `fallback` for the first 400 ms, then a hairline figure with a mono
 * caption. Mount it only while the load is pending, so unmounting stops the loop.
 */
export function LoadingFigure({ figure, label, caption, fallback = null, pending = true, delay = LOADING_FIGURE_DELAY_MS, className }: LoadingFigureProps) {
  const [late, setLate] = useState(delay <= 0);
  useEffect(() => {
    if (delay <= 0) return;
    const t = setTimeout(() => setLate(true), delay);
    return () => clearTimeout(t);
  }, [delay]);
  if (!late) return <>{fallback}</>;
  return (
    <Suspense fallback={fallback}>
      <LoadingCard figure={figure} label={label} caption={caption} pending={pending} className={className} />
    </Suspense>
  );
}
