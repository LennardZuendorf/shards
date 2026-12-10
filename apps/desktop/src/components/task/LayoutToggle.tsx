/**
 * The layout switch of a task list (ttv/16): List | Table | Board, remembered per list in its
 * `ViewStateV2`. The same View menu sets the outer grouping used by Board.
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
          <Icon /> <span>{label}</span>
        </ToggleGroupItem>
      ))}
    </ToggleGroup>
  );
}
