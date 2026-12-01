/**
 * The layout switch of a task list (ttv/16): List | Table | Board, remembered per list in its
 * `ViewStateV2`. Projects add the board's Columns: Section | Status control, which writes
 * grouping level 0 (the board's columns) and keeps deeper levels for List and Table.
 */
import { Columns3Icon, ListIcon, Table2Icon } from "lucide-react";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import type { ViewLayout } from "@/lib/view-state";

const LAYOUTS: { value: ViewLayout; label: string; Icon: typeof ListIcon }[] = [
  { value: "list", label: "List", Icon: ListIcon },
  { value: "table", label: "Table", Icon: Table2Icon },
  { value: "board", label: "Board", Icon: Columns3Icon },
];

const isViewLayout = (v: string): v is ViewLayout => v === "list" || v === "table" || v === "board";

export function LayoutToggle({ value, onChange }: { value: ViewLayout; onChange: (layout: ViewLayout) => void }) {
  return (
    <ToggleGroup type="single" size="sm" variant="outline" value={value} onValueChange={(v) => isViewLayout(v) && v !== value && onChange(v)} aria-label="Layout" data-layout-toggle="">
      {LAYOUTS.map(({ value: v, label, Icon }) => (
        <ToggleGroupItem key={v} value={v} aria-label={label} title={label} className="gap-1.5 px-2.5 text-xs">
          <Icon /> <span className="hidden @2xl/view:inline">{label}</span>
        </ToggleGroupItem>
      ))}
    </ToggleGroup>
  );
}

export type ProjectBoardColumns = "section" | "status";

export function BoardColumnsToggle({ value, onChange }: { value: ProjectBoardColumns | ""; onChange: (columns: ProjectBoardColumns) => void }) {
  return (
    <div className="flex items-center gap-1.5" data-board-columns="">
      <span className="hidden text-xs text-muted-foreground @2xl/view:inline" aria-hidden="true">
        Columns
      </span>
      <ToggleGroup
        type="single"
        size="sm"
        variant="outline"
        value={value}
        onValueChange={(v) => (v === "section" || v === "status") && v !== value && onChange(v)}
        aria-label="Board columns"
      >
        <ToggleGroupItem value="section" aria-label="Board by section" title="Columns: Section" className="px-2.5 text-xs">
          Section
        </ToggleGroupItem>
        <ToggleGroupItem value="status" aria-label="Board by status" title="Columns: Status" className="px-2.5 text-xs">
          Status
        </ToggleGroupItem>
      </ToggleGroup>
    </div>
  );
}
