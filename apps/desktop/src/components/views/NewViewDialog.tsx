/** "New view": a name, a filter query with live validation, and an option to start from the list on screen. */
import { useState } from "react";
import { toast } from "sonner";
import { ShardPicker } from "@/components/shared/ShardPicker";
import type { ProjectIcon } from "@/lib/shards-icons";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { navigate, paths, useRoute } from "@/lib/router";
import { canSaveAsView, canonicalQuery, cleanViewName, foldFilters, mergeQueries, savedViews, scopeQueryFor, viewIdForRoute } from "@/lib/saved-views";
import { parseQuery } from "@/lib/task-query";
import { DEFAULT_VIEW_STATE } from "@/lib/view-state";
import { QueryField } from "./QueryField";
import { useUnsaved } from "@/lib/unsaved";

export function NewViewDialog({ open, onOpenChange, fromCurrent = false }: { open: boolean; onOpenChange: (v: boolean) => void; fromCurrent?: boolean }) {
  const route = useRoute();
  const current = viewIdForRoute(route.name, route.params);
  const source = current && canSaveAsView(current) ? current : null;
  // The query the list on screen stands for: its implicit scope, any old filters and its own query.
  const listQuery = () => {
    if (!source) return "";
    const state = foldFilters(savedViews.listState(source));
    return mergeQueries(scopeQueryFor(source), state.query);
  };
  const [name, setName] = useState("");
  const [icon, setIcon] = useState<ProjectIcon | null>(null);
  const [useCurrent, setUseCurrent] = useState(fromCurrent && !!source);
  const [query, setQuery] = useState(() => (fromCurrent && source ? listQuery() : ""));
  /** The query this dialog filled in itself: only a difference from it is typed text. */
  const [prefilled, setPrefilled] = useState(query);
  useUnsaved("new-view", open && (name.trim() !== "" || query.trim() !== prefilled.trim()));
  const valid = parseQuery(query).ok;
  const label = source ? (source === "inbox" || source === "today" || source === "upcoming" ? source[0].toUpperCase() + source.slice(1) : source.startsWith("view:") ? "this view" : "this list") : "";

  const toggle = (on: boolean) => {
    const prefill = listQuery();
    setUseCurrent(on);
    setPrefilled(on ? prefill : "");
    if (on) setQuery(prefill);
    else if (canonicalQuery(query) === prefill) setQuery("");
  };
  const submit = () => {
    const clean = cleanViewName(name);
    if (!clean || !valid) return;
    const base = useCurrent && source ? foldFilters(savedViews.listState(source)) : DEFAULT_VIEW_STATE;
    const id = savedViews.create(clean, { ...base, query: canonicalQuery(query) }, icon);
    if (!id) {
      toast.error("You have too many saved views. Delete one first.");
      return;
    }
    toast.success(`Saved view “${clean}”`);
    onOpenChange(false);
    navigate(paths.view(id));
  };
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="sm:max-w-lg">
        <form
          onSubmit={(e) => {
            e.preventDefault();
            submit();
          }}
        >
          <DialogHeader>
            <DialogTitle>New view</DialogTitle>
            <DialogDescription>A view is a sidebar destination: every open task that matches a query, shown the way you set it up. Views stay on this device.</DialogDescription>
          </DialogHeader>
          <div className="my-4 grid gap-4">
            <div className="grid gap-1.5">
              <Label htmlFor="new-view-name">View name</Label>
              <Input id="new-view-name" autoFocus value={name} onChange={(e) => setName(e.target.value)} placeholder="e.g. Urgent this week" />
            </div>
            <div className="grid gap-1.5">
              <Label>Icon</Label>
              <ShardPicker value={icon} onChange={setIcon} label="View icon" />
            </div>
            {source && (
              <div className="flex items-center gap-2">
                <Checkbox id="new-view-current" checked={useCurrent} onCheckedChange={(v) => toggle(v === true)} />
                <Label htmlFor="new-view-current" className="font-normal">
                  Start from {label}: its filter, grouping and sort
                </Label>
              </div>
            )}
            <QueryField value={query} onChange={setQuery} />
          </div>
          <DialogFooter>
            <Button type="button" variant="ghost" onClick={() => onOpenChange(false)}>
              Cancel
            </Button>
            <Button type="submit" disabled={!cleanViewName(name) || !valid}>
              Create view
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}
