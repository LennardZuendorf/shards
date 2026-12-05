import type { ReactNode } from "react";
import { useConnection } from "@/lib/query";
import type { HairlineName } from "./HairlineFigure";
import { LoadingFigure } from "./LoadingFigure";

export interface ViewLoadingProps {
  figure: HairlineName;
  label: string;
  caption: string;
  fallback?: ReactNode;
  className?: string;
}

/**
 * Full-view loading state. While the host connection itself is still being made, the wait is the
 * connection, not the files: that shows the dish (`host: connecting`) instead of the view's figure.
 * One LoadingFigure instance serves both, so the 400 ms delay is not restarted when the connection comes up.
 */
export function ViewLoading({ figure, label, caption, fallback, className }: ViewLoadingProps) {
  const conn = useConnection();
  if (conn === "connecting") return <LoadingFigure figure="dish" label="Connecting to the host" caption="host: connecting" fallback={fallback} className={className} />;
  return <LoadingFigure figure={figure} label={label} caption={caption} fallback={fallback} className={className} />;
}
