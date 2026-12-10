import { useEffect, useRef, type PointerEvent } from "react";
import type { usePaneWidth } from "@/hooks/use-pane-width";

export function PaneResizeHandle({ pane, controls }: { pane: ReturnType<typeof usePaneWidth>; controls: string }) {
  const drag = useRef<{ id: number; x: number; width: number } | null>(null);
  const { setPreview } = pane;
  useEffect(() => () => setPreview(null), [setPreview]);
  const pointerWidth = (event: PointerEvent) => {
    const start = drag.current;
    return start && start.id === event.pointerId ? start.width + (event.clientX - start.x) * pane.direction : null;
  };
  const cancel = (event: PointerEvent) => {
    if (drag.current?.id !== event.pointerId) return;
    drag.current = null;
    setPreview(null);
  };
  return (
    <div
      role="separator"
      data-pane-resize=""
      tabIndex={0}
      aria-label={`Resize ${pane.name}`}
      aria-controls={controls}
      aria-orientation="vertical"
      aria-valuemin={pane.min}
      aria-valuemax={pane.max}
      aria-valuenow={pane.width}
      aria-valuetext={`${pane.width} pixels`}
      className={`absolute inset-y-0 z-20 w-2 cursor-col-resize touch-none select-none outline-none after:absolute after:inset-y-0 after:left-1/2 after:w-px hover:after:bg-border focus-visible:after:w-0.5 focus-visible:after:bg-ring ${pane.direction === 1 ? "-right-1" : "left-0"}`}
      onPointerDown={(event) => {
        if (!event.isPrimary || event.button !== 0 || drag.current) return;
        event.preventDefault(); // Keep focus and any unsaved selection in the active editor.
        event.currentTarget.setPointerCapture(event.pointerId);
        drag.current = { id: event.pointerId, x: event.clientX, width: pane.width };
        setPreview(pane.width);
      }}
      onPointerMove={(event) => {
        const width = pointerWidth(event);
        if (width !== null) setPreview(width);
      }}
      onPointerUp={(event) => {
        const width = pointerWidth(event);
        if (width === null) return;
        const moved = event.clientX !== drag.current?.x;
        drag.current = null;
        if (moved) pane.commit(width);
        else setPreview(null);
      }}
      onPointerCancel={cancel}
      onLostPointerCapture={cancel}
      onKeyDown={(event) => {
        const step = 16 * pane.direction;
        const widths: Record<string, number> = {
          ArrowLeft: pane.width - step,
          ArrowRight: pane.width + step,
          Home: pane.min,
          End: pane.max,
        };
        if (!Object.hasOwn(widths, event.key)) return;
        event.preventDefault();
        event.stopPropagation();
        pane.commit(widths[event.key]);
      }}
    />
  );
}
