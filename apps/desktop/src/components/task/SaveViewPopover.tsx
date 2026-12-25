/**
 * "Save view" on a regular list (R44, ttv/12): names a new saved view and shows what it will keep.
 * The query (the list's scope plus its filter) is always kept; layout, grouping, sort, columns and
 * density can each be left at their defaults. Saving never changes tasks or the list itself.
 */
import { ShardPicker } from "@/components/shared/ShardPicker";
import { ShardsGlyph } from "@/components/shared/ShardsIcon";
import type { ProjectIcon } from "@/lib/shards-icons";
import { useId, useState } from "react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { useProjects } from "@/lib/hooks";
import { navigate, paths } from "@/lib/router";
import { PART_LABEL, SAVED_VIEW_PARTS, cleanViewName, mergeQueries, savedViews, scopeQueryFor, summarizeViewState, type SavedViewPart } from "@/lib/saved-views";
import type { ViewId } from "@/lib/ui-contract";
import type { ViewStateV2 } from "@/lib/view-state";
import { useUnsaved } from "@/lib/unsaved";

function defaultName(view: ViewId, projectTitle: (id: string) => string | undefined): string {
  if (view === "inbox" || view === "today" || view === "upcoming") return view[0].toUpperCase() + view.slice(1);
  if (view.startsWith("project:")) return projectTitle(view.slice("project:".length)) ?? "Project";
  if (view.startsWith("label:")) return `@${view.slice("label:".length)}`;
  return "";
}

export function SaveViewPopover({ view, state }: { view: ViewId; state: ViewStateV2 }) {
  const projects = useProjects();
  const projectTitle = (id: string) => projects.data?.find((p) => p.id === id)?.title;
  const [open, setOpen] = useState(false);
  const [name, setName] = useState("");
  const [icon, setIcon] = useState<ProjectIcon | null>(null);
  const [openedName, setOpenedName] = useState("");
  useUnsaved("save-view", open && name.trim() !== openedName.trim());
  const [keep, setKeep] = useState<Record<SavedViewPart, boolean>>({ layout: true, grouping: true, sorting: true, columns: true, density: true });
  const ids = useId();
  const summary = summarizeViewState(state);
  const query = mergeQueries(scopeQueryFor(view), state.query);
  const clean = cleanViewName(name);

  const onOpenChange = (next: boolean) => {
    if (next) {
      const suggested = defaultName(view, projectTitle);
      setName(suggested);
      setOpenedName(suggested);
      setIcon(null);
      setKeep({ layout: true, grouping: true, sorting: true, columns: true, density: true });
    }
    setOpen(next);
  };

  const save = () => {
    if (!clean) return;
    const id = savedViews.saveCurrentAsView(view, clean, keep, icon);
    if (!id) {
      toast.error("You have too many saved views. Delete one first.");
      return;
    }
    toast.success(`Saved view “${clean}”`);
    setOpen(false);
    navigate(paths.view(id));
  };

  return (
    <Popover open={open} onOpenChange={onOpenChange}>
      <PopoverTrigger asChild>
        <Button variant="ghost" size="xs" className="text-muted-foreground" data-save-view="">
          <ShardsGlyph.view /> Save view
        </Button>
      </PopoverTrigger>
      <PopoverContent align="end" className="w-[min(26rem,calc(100vw-2rem))] rounded-(--radius-sheet) p-0" data-save-view-popover="">
        <form
          onSubmit={(e) => {
            e.preventDefault();
            save();
          }}
        >
          <div className="grid gap-4 p-(--task-popover-pad)">
            <div className="grid gap-1.5">
              <Label htmlFor={`${ids}-name`}>View name</Label>
              <Input id={`${ids}-name`} autoFocus value={name} onChange={(e) => setName(e.target.value)} placeholder="e.g. Urgent this week" />
            </div>
            <div className="grid gap-1.5">
              <Label>Icon</Label>
              <ShardPicker value={icon} onChange={setIcon} label="View icon" />
            </div>
            <fieldset className="grid gap-1">
              <legend className="mb-1 text-xs font-medium tracking-wide text-muted-foreground uppercase">What will be stored</legend>
              <div className="flex items-start gap-2 rounded-md px-1 py-1 text-[13px]">
                <Checkbox id={`${ids}-query`} checked disabled aria-describedby={`${ids}-query-text`} />
                <Label htmlFor={`${ids}-query`} className="w-16 shrink-0 font-normal">
                  Query
                </Label>
                <code id={`${ids}-query-text`} className="min-w-0 flex-1 font-mono text-xs break-words text-muted-foreground">
                  {query || "No filter: every open task"}
                </code>
              </div>
              {SAVED_VIEW_PARTS.map((part) => (
                <div key={part} className="flex items-start gap-2 rounded-md px-1 py-1 text-[13px]">
                  <Checkbox id={`${ids}-${part}`} checked={keep[part]} onCheckedChange={(v) => setKeep((k) => ({ ...k, [part]: v === true }))} />
                  <Label htmlFor={`${ids}-${part}`} className="w-16 shrink-0 font-normal">
                    {PART_LABEL[part]}
                  </Label>
                  <span className="min-w-0 flex-1 text-xs text-muted-foreground">{summary[part]}</span>
                </div>
              ))}
            </fieldset>
            <p className="text-xs text-muted-foreground">Unchecked settings start from their defaults. Tasks are never changed by saving a view.</p>
          </div>
          <div className="flex justify-end gap-2.5 border-t px-(--task-popover-pad) py-3">
            <Button type="button" variant="ghost" size="sm" onClick={() => setOpen(false)}>
              Cancel
            </Button>
            <Button type="submit" size="sm" disabled={!clean}>
              Save view
            </Button>
          </div>
        </form>
      </PopoverContent>
    </Popover>
  );
}
