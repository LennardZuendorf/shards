/** The bottom action bar while several tasks are selected (Shift/⌘-click, Shift+J/K). Esc clears. */
import { CheckIcon, FlagIcon, Trash2Icon, XIcon } from "lucide-react";
import { ShardsGlyph } from "@/components/shared/ShardsIcon";
import { useEffect, useState, type ReactNode } from "react";
import { Kbd } from "@/components/shared/Kbd";
import { Button } from "@/components/ui/button";
import { DropdownMenu, DropdownMenuContent, DropdownMenuTrigger } from "@/components/ui/dropdown-menu";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { useBulkActions } from "./bulk";
import { LabelPickerContent, MemberPickerContent, PriorityItems, ProjectPickerContent, ScheduleContent } from "./pickers";
import { clearMulti, useMultiCount } from "./selection";

function Pop({ icon, label, children }: { icon: ReactNode; label: string; children: (close: () => void) => ReactNode }) {
  const [open, setOpen] = useState(false);
  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger asChild>
        <Button variant="ghost" size="sm" className="gap-1.5" aria-label={label} title={label}>
          {icon}
          <span className="hidden @3xl/view:inline">{label}</span>
        </Button>
      </PopoverTrigger>
      <PopoverContent side="top" align="center" className="w-auto p-0">
        {children(() => setOpen(false))}
      </PopoverContent>
    </Popover>
  );
}

export function BulkBar() {
  const count = useMultiCount();
  const bulk = useBulkActions();
  const [confirming, setConfirming] = useState(false);
  const [lastCount, setLastCount] = useState(count);

  // A selection that falls below two closes the bar; the question must not be waiting when the
  // operator next selects two rows. Adjusted during render, not in an effect, so the bar and the
  // question are in the same commit and no cascading render runs after the paint.
  if (count !== lastCount) {
    setLastCount(count);
    if (count < 2) setConfirming(false);
  }

  // While the question is open, a list shortcut (`1`–`4`, `e`, `l`, …) must not edit the rows it
  // is asking about. The registry skips a key whose default was prevented, so a capture listener
  // is the seam; Escape and Tab stay live (Escape closes the question, Tab moves focus).
  useEffect(() => {
    if (!confirming) return;
    const block = (e: KeyboardEvent) => {
      if (e.key === "Escape" || e.key === "Tab") return;
      e.preventDefault();
    };
    window.addEventListener("keydown", block, true);
    return () => window.removeEventListener("keydown", block, true);
  }, [confirming]);

  if (count < 2) return null;

  // R36: bulk delete of two or more confirms with the count; nothing is written until Delete.
  // The bar itself is the anchor (design.md: a confirm popover, never a full-screen modal), so
  // the question replaces the controls in place and Cancel is the default focus — a destructive
  // action is never the Enter key.
  if (confirming) {
    return (
      <div
        role="alertdialog"
        aria-label={`Confirm deleting ${count} tasks`}
        data-bulk-bar=""
        data-bulk-confirm=""
        onKeyDown={(e) => {
          if (e.key === "Escape") {
            e.stopPropagation();
            setConfirming(false);
          }
        }}
        className="sticky bottom-6 z-40 mx-auto mt-2 flex w-fit max-w-full items-center gap-2 overflow-x-auto rounded-(--radius-sheet) bg-popover px-3 py-2 whitespace-nowrap text-popover-foreground shadow-(--sh-shadow-lift)"
      >
        <span className="pl-2 text-[13px]">
          Delete {count} tasks? They move to the Trash. Undo for 10 s.
        </span>
        <Button variant="ghost" size="sm" autoFocus data-bulk-confirm-cancel="" onClick={() => setConfirming(false)}>
          Cancel
        </Button>
        <Button
          variant="destructive"
          size="sm"
          data-bulk-confirm-delete=""
          onClick={() => {
            setConfirming(false);
            bulk.remove();
          }}
        >
          Delete
        </Button>
      </div>
    );
  }

  return (
    <div
      role="toolbar"
      aria-label={`${count} tasks selected`}
      data-bulk-bar=""
      className="sticky bottom-6 z-40 mx-auto mt-2 flex w-fit max-w-full items-center gap-1 overflow-x-auto rounded-(--radius-sheet) bg-popover px-3 py-2 whitespace-nowrap text-popover-foreground ring-1 ring-border"
    >
      <span className="pr-3.5 pl-2 text-[13px] font-medium tabular-nums">{count} selected</span>
      <Pop icon={<ShardsGlyph.due />} label="Schedule">
        {(close) => <ScheduleContent due={null} onPick={(d) => (bulk.schedule(d), close())} onDone={close} />}
      </Pop>
      <DropdownMenu>
        <DropdownMenuTrigger asChild>
          <Button variant="ghost" size="sm" className="gap-1.5" aria-label="Priority" title="Priority">
            <FlagIcon />
            <span className="hidden @3xl/view:inline">Priority</span>
          </Button>
        </DropdownMenuTrigger>
        <DropdownMenuContent side="top" className="w-44">
          <PriorityItems value={null} onPick={bulk.setPriority} />
        </DropdownMenuContent>
      </DropdownMenu>
      <Pop icon={<ShardsGlyph.project />} label="Move">
        {(close) => <ProjectPickerContent project={undefined} onPick={(p, s) => (bulk.moveTo(p, s), close())} />}
      </Pop>
      <Pop icon={<ShardsGlyph.label />} label="Label">
        {(close) => <LabelPickerContent value={[]} onChange={(ls) => (ls[0] && bulk.addLabel(ls[0]), close())} />}
      </Pop>
      <Pop icon={<ShardsGlyph.human />} label="Assign">
        {(close) => <MemberPickerContent value={null} onPick={(id) => (bulk.assign(id), close())} />}
      </Pop>
      <Button variant="ghost" size="sm" className="gap-1.5" onClick={bulk.complete} aria-label="Complete" title="Complete">
        <CheckIcon />
        <span className="hidden @3xl/view:inline">Complete</span>
      </Button>
      <Button variant="ghost" size="sm" className="gap-1.5 text-destructive hover:text-destructive" onClick={() => setConfirming(true)} aria-label="Delete" title="Delete">
        <Trash2Icon />
        <span className="hidden @3xl/view:inline">Delete</span>
      </Button>
      <span className="mx-2 h-5 w-px bg-border" />
      <Button variant="ghost" size="icon-sm" onClick={clearMulti} aria-label="Clear selection" title="Clear selection (Esc)">
        <XIcon />
      </Button>
      <Kbd keys="escape" className="mr-1 hidden @3xl/view:inline-flex" />
    </div>
  );
}
