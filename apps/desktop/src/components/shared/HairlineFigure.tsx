import type { Figure, HairlineOptions } from "@lucasmarkes/hairline";
import { useEffect, useRef, useState, type CSSProperties } from "react";
import * as figures from "../hairline/figures";
import { cn } from "@/lib/utils";

export type HairlineName = keyof typeof figures;

/** Figures that are keyboard-focusable groups: they must stay exposed to assistive tech. */
const FOCUSABLE: ReadonlySet<HairlineName> = new Set(["riffle"]);

/** Hairline reads six custom properties; all of them come from the Shards tokens, so the figure follows light/dark with the rest of the app (the plate is the card it sits on). */
const THEME: CSSProperties = {
  ["--hairline-plate" as string]: "var(--sh-card)",
  ["--hairline-hi" as string]: "var(--sh-fg)",
  ["--hairline-edge" as string]: "var(--sh-muted)",
  ["--hairline-mid" as string]: "color-mix(in srgb, var(--sh-muted) 85%, var(--sh-card))",
  ["--hairline-lo" as string]: "color-mix(in srgb, var(--sh-muted) 70%, var(--sh-card))",
  ["--hairline-stroke" as string]: "1.25",
};

function usePrefersReducedMotion(): boolean {
  const [reduced, setReduced] = useState(() => typeof matchMedia === "function" && matchMedia("(prefers-reduced-motion: reduce)").matches);
  useEffect(() => {
    if (typeof matchMedia !== "function") return;
    const mq = matchMedia("(prefers-reduced-motion: reduce)");
    const on = () => setReduced(mq.matches);
    on();
    mq.addEventListener("change", on);
    return () => mq.removeEventListener("change", on);
  }, []);
  return reduced;
}

export interface HairlineFigureProps {
  name: HairlineName;
  /** Accessible name of the figure. */
  label: string;
  /** How strongly the figure answers the pointer, 0..1. */
  intensity?: number;
  /** Hide the figure from assistive tech (ignored for focusable figures). */
  decorative?: boolean;
  /** Loop the figure on its own. Only for a load that is pending (see design-loading-states); ignored under prefers-reduced-motion. */
  play?: boolean;
  className?: string;
}

/**
 * One hairline figure in a 5:4 box that fills its parent's width (size it from the layout).
 * Pointer response only unless `play` is passed, which loading states do while a load is pending.
 * With prefers-reduced-motion it is drawn at rest and ignores the pointer and the keyboard.
 */
export function HairlineFigure({ name, label, intensity = 0.35, decorative = false, play, className }: HairlineFigureProps) {
  const host = useRef<HTMLDivElement>(null);
  const figure = useRef<Figure | null>(null);
  const reduced = usePrefersReducedMotion();
  const playing = play === undefined ? undefined : play && !reduced;
  const base = (): HairlineOptions => ({ intensity, label, ...(playing === undefined ? {} : { play: playing }) });
  const options = useRef<HairlineOptions>(base());
  useEffect(() => {
    options.current = base();
  });

  useEffect(() => {
    const el = host.current;
    if (!el) return;
    const fig = figures[name](el, { ...options.current, theme: "auto" });
    figure.current = fig;
    if (reduced) el.tabIndex = -1;
    return () => {
      fig.destroy();
      figure.current = null;
    };
  }, [name, reduced]);

  useEffect(() => {
    figure.current?.update({ intensity, label, ...(playing === undefined ? {} : { play: playing }) });
  }, [intensity, label, playing]);

  return (
    <div
      ref={host}
      data-hairline-figure={name}
      aria-hidden={decorative && !FOCUSABLE.has(name) ? true : undefined}
      style={THEME}
      className={cn("w-full", reduced && "pointer-events-none", className)}
    />
  );
}
