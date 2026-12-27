/** A Table column header (ttv/15): sort button with index badge, and the resize handle. */
import type { Column } from "@tanstack/react-table";
import { ArrowDownIcon, ArrowUpIcon } from "lucide-react";
import { useRef, useSyncExternalStore, type CSSProperties, type ReactNode } from "react";
import { COLUMN_MAX_WIDTH, type ColumnId } from "@/lib/view-state";
import { cn } from "@/lib/utils";
import { clampWidth, keyboardResize, minWidthOf } from "./table-state";

export interface HeaderCellProps<T> {
  column: Column<T, unknown>;
  label: string;
  width: number;
  /** The column fills the free room, so `width` is not what it measures on screen. */
  fluid?: boolean;
  /** More than one sort key: show the index badges. */
  multiSort: boolean;
  /** Live width while the handle is dragged; `null` ends the drag. */
  onDraft: (id: ColumnId, width: number | null) => void;
  onResize: (id: ColumnId, width: number) => void;
  style?: CSSProperties;
  className?: string;
  children?: ReactNode;
}

const ARIA_SORT = { asc: "ascending", desc: "descending" } as const;

export function HeaderCell<T>({ column, label, width: set, fluid = false, multiSort, onDraft, onResize, style, className, children }: HeaderCellProps<T>) {
  const id = column.id as ColumnId;
  const sortable = column.getCanSort();
  const dir = column.getIsSorted();
  const index = column.getSortIndex();
  const drag = useRef<{ x: number; w: number; last: number } | null>(null);
  const cell = useRef<HTMLTableCellElement>(null);
  const onScreen = () => (fluid && Math.round(cell.current?.getBoundingClientRect().width ?? 0)) || set;
  // Resizing and the reported value start from what is on screen.
  const width = useSyncExternalStore((changed) => {
    if (!fluid || !cell.current || typeof ResizeObserver === "undefined") return () => {};
    const observer = new ResizeObserver(changed);
    observer.observe(cell.current);
    return () => observer.disconnect();
  }, onScreen);

  return (
    <th
      ref={cell}
      scope="col"
      aria-sort={sortable ? (dir ? ARIA_SORT[dir] : "none") : undefined}
      data-column={id}
      style={style}
      className={cn("group/th sticky top-0 z-20 h-(--task-head-h) border-b border-border bg-card px-(--task-cell-px) text-left align-middle text-[13px] font-normal text-muted-foreground", className)}
    >
      {children ??
        (sortable ? (
          <button
            type="button"
            onClick={column.getToggleSortingHandler()}
            title="Click to sort, Shift-click to add a sort key"
            className={cn(
              "inline-flex h-7 max-w-full min-w-0 items-center gap-1 rounded-md hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none",
              dir && "text-foreground",
            )}
          >
            <span className="truncate">{label}</span>
            {dir === "asc" && <ArrowUpIcon aria-hidden className="size-3 shrink-0" />}
            {dir === "desc" && <ArrowDownIcon aria-hidden className="size-3 shrink-0" />}
            {dir && multiSort && index >= 0 && (
              <span data-sort-index={index + 1} className="inline-flex h-4 min-w-4 shrink-0 items-center justify-center rounded-[5px] bg-accent px-1 text-xs leading-none text-foreground">
                <span className="sr-only">sort key </span>
                {index + 1}
              </span>
            )}
          </button>
        ) : (
          <span className="block truncate">{label}</span>
        ))}
      {column.getCanResize() && (
        <div
          role="separator"
          aria-orientation="vertical"
          aria-label={`Resize ${label}`}
          aria-valuenow={width}
          aria-valuemin={minWidthOf(id)}
          // A title filling a wide window can measure past the largest width someone can set.
          aria-valuemax={Math.max(COLUMN_MAX_WIDTH, width)}
          tabIndex={0}
          data-resize-handle={id}
          onClick={(e) => e.stopPropagation()}
          onPointerDown={(e) => {
            e.preventDefault();
            e.stopPropagation();
            e.currentTarget.setPointerCapture?.(e.pointerId);
            const from = onScreen();
            drag.current = { x: e.clientX, w: from, last: from };
          }}
          onPointerMove={(e) => {
            const d = drag.current;
            if (!d) return;
            const delta = e.clientX - d.x;
            const next = clampWidth(id, d.w + delta);
            // Growing never narrows a column that is already past the clamp.
            d.last = delta > 0 ? Math.max(d.w, next) : next;
            onDraft(id, d.last);
          }}
          onPointerUp={(e) => {
            const d = drag.current;
            drag.current = null;
            e.currentTarget.releasePointerCapture?.(e.pointerId);
            onDraft(id, null);
            if (d && d.last !== d.w) onResize(id, d.last);
          }}
          onPointerCancel={() => {
            drag.current = null;
            onDraft(id, null);
          }}
          onKeyDown={(e) => {
            const from = onScreen();
            const next = keyboardResize(id, from, e.key, e.shiftKey);
            if (next === null) return;
            e.preventDefault();
            e.stopPropagation();
            const narrows = next < from && (e.key === "ArrowRight" || e.key === "End");
            if (next !== from && !narrows) onResize(id, next);
          }}
          className="absolute top-1.5 right-0 bottom-1.5 w-2 cursor-col-resize touch-none rounded-sm after:absolute after:inset-y-0 after:right-[3px] after:w-px after:bg-border after:opacity-0 group-hover/th:after:opacity-100 hover:after:bg-ring focus-visible:outline-none focus-visible:after:bg-ring focus-visible:after:opacity-100"
        />
      )}
    </th>
  );
}
