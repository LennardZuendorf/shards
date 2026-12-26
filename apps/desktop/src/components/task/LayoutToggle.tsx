/**
 * The layout switch of a task list (ttv/16): List | Table | Board, remembered per list in its
 * `ViewStateV2`. The same View menu sets the outer grouping used by Board.
 */
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import type { ViewLayout } from "@/lib/view-state";

const LAYOUTS: { value: ViewLayout; label: string }[] = [
  { value: "list", label: "List" },
  { value: "table", label: "Table" },
  { value: "board", label: "Board" },
];

const isViewLayout = (v: string): v is ViewLayout => v === "list" || v === "table" || v === "board";

export function LayoutToggle({ value, onChange }: { value: ViewLayout; onChange: (layout: ViewLayout) => void }) {
  return (
    <ToggleGroup type="single" size="sm" spacing={0.5} value={value} onValueChange={(v) => isViewLayout(v) && v !== value && onChange(v)} aria-label="Layout" data-layout-toggle="" highlightClassName="rounded-(--radius-nav) bg-(--sh-selection)">
      {LAYOUTS.map(({ value: v, label }) => (
        <ToggleGroupItem key={v} value={v} aria-label={label} className="h-(--h-control-row) rounded-(--radius-nav) px-3 text-[13px] font-normal text-muted-foreground hover:bg-(--sh-raise) data-[state=on]:text-foreground">
          {label}
        </ToggleGroupItem>
      ))}
    </ToggleGroup>
  );
}
