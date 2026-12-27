/**
 * Windowing for long lists (R: at most 80 rows mounted), on `@tanstack/react-virtual`.
 *
 * The list keeps its own markup: rows stay in normal flow and the unmounted ones become spacer
 * heights, so headers, drag transforms and several lists in one scroller work as before. Rows in
 * `keep` (the cursor, a row being edited or dragged, a sticky header) are mounted wherever they
 * are, so focus, shortcuts and popovers never lose their element.
 */
import { defaultRangeExtractor, measureElement, useVirtualizer, type Range, type Virtualizer } from "@tanstack/react-virtual";
import { useLayoutEffect, useState } from "react";

/** Lists up to this many rows are drawn whole. */
export const VIRTUAL_THRESHOLD = 80;
const OVERSCAN = 6;

export interface VirtualRow {
  index: number;
  /** Height of the unmounted rows just above this one. */
  gap: number;
}

export interface VirtualRowsOptions {
  count: number;
  enabled: boolean;
  estimate: number;
  getKey: (index: number) => string;
  /** The scrolling element around the list. */
  scroller: (anchor: HTMLElement) => HTMLElement | null;
  /** Indexes to mount whatever the scroll position; for a sticky header, from the range start. */
  keep?: (start: number) => readonly number[];
}

export function useVirtualRows({ count, enabled, estimate, getKey, scroller, keep }: VirtualRowsOptions) {
  const [anchor, setAnchor] = useState<HTMLElement | null>(null);
  const [margin, setMargin] = useState(0);
  // A list out of sight mounts nothing of its own: the virtualizer would clamp to its first or
  // last rows, which adds up over many grouped lists.
  const [near, setNear] = useState(true);
  const scrollElement = enabled && anchor ? scroller(anchor) : null;
  const on = !!scrollElement;

  // Where the list starts inside the scroller, and whether it is in sight. Both are read on every
  // scroll: the virtualizer only renders again when its own clamped range changes.
  useLayoutEffect(() => {
    if (!anchor || !scrollElement) return;
    const locate = () => {
      const list = anchor.getBoundingClientRect();
      const view = scrollElement.getBoundingClientRect();
      const next = Math.round(list.top - view.top + scrollElement.scrollTop);
      setMargin((previous) => (Math.abs(previous - next) > 1 ? next : previous));
      const reach = OVERSCAN * estimate;
      setNear(list.top < view.bottom + reach && list.bottom > view.top - reach);
    };
    locate();
    scrollElement.addEventListener("scroll", locate, { passive: true });
    const unlisten = () => scrollElement.removeEventListener("scroll", locate);
    if (typeof ResizeObserver === "undefined") return unlisten;
    // Every box around the list: one of them grows with whatever changes above it. The
    // scroller's own child is not enough, as it can be fixed at the pane's height.
    const observer = new ResizeObserver(locate);
    for (let box = anchor.parentElement; box && box !== scrollElement; box = box.parentElement) observer.observe(box);
    return () => {
      unlisten();
      observer.disconnect();
    };
  });

  const virtualizer: Virtualizer<HTMLElement, Element> = useVirtualizer({
    enabled: on,
    count,
    getScrollElement: () => scrollElement,
    estimateSize: () => estimate,
    // A row measured before it has a layout reads 0, which would mount the whole list.
    measureElement: (element, entry, instance) => measureElement(element, entry, instance) || estimate,
    getItemKey: getKey,
    // Attaching scrolls the pane to this offset: a list that joins a scrolled pane (a group
    // expanded, a list grown past the threshold) must leave it where it is.
    initialOffset: () => scrollElement?.scrollTop ?? 0,
    scrollMargin: margin,
    overscan: OVERSCAN,
    rangeExtractor: (range: Range) => {
      const shown = new Set(near ? defaultRangeExtractor(range) : []);
      for (const index of keep?.(near ? range.startIndex : count) ?? []) if (index >= 0 && index < count) shown.add(index);
      return [...shown].sort((a, b) => a - b);
    },
  });

  if (!on) {
    // A long list draws nothing until its element is known (the same commit), so it is never
    // mounted whole first. Without a scroller around it, it is drawn whole.
    const drawn = enabled && !anchor ? 0 : count;
    return { setAnchor, virtualised: false, rows: Array.from({ length: drawn }, (_, index): VirtualRow => ({ index, gap: 0 })), tail: 0, measure: undefined };
  }
  let end = 0;
  const rows = virtualizer.getVirtualItems().map((item): VirtualRow => {
    const start = item.start - margin;
    const gap = Math.max(0, start - end);
    end = start + item.size;
    return { index: item.index, gap };
  });
  return { setAnchor, virtualised: true, rows, tail: Math.max(0, virtualizer.getTotalSize() - end), measure: virtualizer.measureElement };
}
