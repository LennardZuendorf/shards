import { useId, useLayoutEffect, useRef, useState, type ReactNode, type RefObject } from "react";
import { Button } from "@/components/ui/button";

type Props = {
  children: ReactNode;
  label: string;
  id?: string;
  viewportRef?: RefObject<HTMLDivElement | null>;
  viewportClassName?: string;
  contentClassName?: string;
  detail?: boolean;
};

/** A cue outside the viewport, measured against the full available pane height. */
export function ScrollPane({ children, label, id, viewportRef, viewportClassName = "", contentClassName = "flow-root", detail = false }: Props) {
  const bodyRef = useRef<HTMLDivElement>(null);
  const localRef = useRef<HTMLDivElement>(null);
  const contentRef = useRef<HTMLDivElement>(null);
  const buttonRef = useRef<HTMLButtonElement>(null);
  const generatedId = useId();
  const scrollId = id ?? generatedId;
  const [more, setMore] = useState(false);
  const scrollerRef = viewportRef ?? localRef;

  useLayoutEffect(() => {
    const body = bodyRef.current;
    const scroller = scrollerRef.current;
    const content = contentRef.current;
    if (!body || !scroller || !content) return;
    const update = () => {
      const hasMore = scroller.scrollHeight - Math.max(scroller.scrollTop, 0) > body.clientHeight + 1;
      if (!hasMore && document.activeElement === buttonRef.current) scroller.focus({ preventScroll: true });
      setMore(hasMore);
    };
    const resize = new ResizeObserver(update);
    resize.observe(body);
    resize.observe(content);
    let observedChildren: Element[] = [];
    const observeChildren = () => {
      const next = Array.from(content.children);
      observedChildren.filter(child => !next.includes(child)).forEach(child => resize.unobserve(child));
      next.filter(child => !observedChildren.includes(child)).forEach(child => resize.observe(child));
      observedChildren = next;
    };
    observeChildren();
    let frame = 0;
    const mutation = new MutationObserver(() => {
      if (frame) return;
      frame = requestAnimationFrame(() => { frame = 0; observeChildren(); update(); });
    });
    mutation.observe(content, { childList: true, subtree: true, characterData: true, attributes: true });
    scroller.addEventListener("scroll", update, { passive: true });
    update();
    return () => { resize.disconnect(); mutation.disconnect(); cancelAnimationFrame(frame); scroller.removeEventListener("scroll", update); };
  }, [scrollerRef]);

  return (
    <div ref={bodyRef} className="flex min-h-0 min-w-0 flex-1 flex-col">
      <div ref={scrollerRef} id={scrollId} data-detail-scroll={detail ? "" : undefined} role="region" aria-label={label} tabIndex={0} className={`min-h-0 flex-1 overflow-y-auto focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-ring ${viewportClassName}`}>
        <div ref={contentRef} className={contentClassName}>{children}</div>
      </div>
      {more && <div className="flex h-7 shrink-0 items-center justify-end px-3">
        <Button ref={buttonRef} variant="ghost" size="xs" aria-controls={scrollId} aria-label={`More below ↓ — ${label}`} className="text-muted-foreground" onClick={() => {
          const scroller = scrollerRef.current;
          scroller?.scrollBy({ top: scroller.clientHeight, behavior: "instant" });
        }}>More below ↓</Button>
      </div>}
    </div>
  );
}
