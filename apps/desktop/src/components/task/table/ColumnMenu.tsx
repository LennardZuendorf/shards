/** The Table column menu (ttv/15): visibility, order, title pinning and reset. */
import type { Table } from "@tanstack/react-table";
import { ChevronLeftIcon, ChevronRightIcon, EyeIcon, PinIcon, RotateCcwIcon } from "lucide-react";
import { useId } from "react";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { columnSpec } from "@/lib/task-columns";
import type { ColumnId, ColumnState } from "@/lib/view-state";
import { cn } from "@/lib/utils";
import { canMoveColumn, defaultColumns, moveColumn, PINNED_TITLE } from "./table-state";

export interface ColumnMenuProps<T> {
  table: Table<T>;
  columns: ColumnState;
}

const moveButtonClass = "rounded text-muted-foreground focus-visible:ring-2 disabled:opacity-30";

export function ColumnMenu<T>({ table, columns }: ColumnMenuProps<T>) {
  const base = useId();
  const pinned = PINNED_TITLE.every((id) => columns.pinned?.includes(id));
  const ids = columns.order.filter((id) => id !== "select");

  const reset = () => {
    const d = defaultColumns();
    table.setColumnVisibility({ ...d.visibility });
    table.setColumnOrder([...d.order]);
    table.setColumnSizing({ ...d.sizing });
    table.setColumnPinning({ left: [], right: [] });
  };
  const move = (id: ColumnId, delta: -1 | 1) => {
    const next = moveColumn(columns.order, columns.visibility, id, delta);
    if (next) table.setColumnOrder(next);
  };

  return (
    <Popover>
      <PopoverTrigger
        render={<Button variant="ghost" size="icon-sm" aria-label="Columns" title="Columns" className="rounded-md text-muted-foreground focus-visible:ring-2">
          <EyeIcon />
        </Button>}
      />
      <PopoverContent align="end" className="w-72 p-1.5" aria-label="Columns">
        <div className="px-2 pt-1 pb-1.5 font-mono text-xs tracking-[0.08em] text-muted-foreground uppercase">Columns</div>
        <ul className="flex flex-col" aria-label="Columns">
          {ids.map((id) => {
            const spec = columnSpec(id);
            const column = table.getColumn(id);
            if (!spec || !column) return null;
            const label = spec.label;
            const cbId = `${base}-${id}`;
            return (
              <li key={id} data-column-option={id} className="flex h-8 items-center gap-2 rounded-md px-2 hover:bg-accent/60">
                <Checkbox
                  id={cbId}
                  checked={columns.visibility[id] !== false}
                  disabled={!column.getCanHide()}
                  onCheckedChange={(v) => column.toggleVisibility(v === true)}
                />
                <label htmlFor={cbId} className={cn("min-w-0 flex-1 truncate text-sm", !column.getCanHide() && "text-muted-foreground")}>
                  {label}
                </label>
                <Button variant="ghost" size="icon-xs" type="button" aria-label={`Move ${label} left`} disabled={!canMoveColumn(columns.order, columns.visibility, id, -1)} onClick={() => move(id, -1)} className={moveButtonClass}>
                  <ChevronLeftIcon className="size-3.5" />
                </Button>
                <Button variant="ghost" size="icon-xs" type="button" aria-label={`Move ${label} right`} disabled={!canMoveColumn(columns.order, columns.visibility, id, 1)} onClick={() => move(id, 1)} className={moveButtonClass}>
                  <ChevronRightIcon className="size-3.5" />
                </Button>
              </li>
            );
          })}
        </ul>
        <div className="mt-1 flex items-center gap-1 border-t border-border/70 pt-1.5">
          <Button
            variant="ghost"
            size="sm"
            aria-pressed={pinned}
            onClick={() => table.setColumnPinning({ left: pinned ? [] : [...PINNED_TITLE], right: [] })}
          >
            <PinIcon /> {pinned ? "Unpin task column" : "Pin task column"}
          </Button>
          <Button variant="ghost" size="sm" className="ml-auto" onClick={reset}>
            <RotateCcwIcon /> Reset columns
          </Button>
        </div>
      </PopoverContent>
    </Popover>
  );
}
