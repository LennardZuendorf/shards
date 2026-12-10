/** The filter strip under a task view's header (R44): the query bar with its chips, and the "filtered to zero" state (R28). */
import { useEffect } from "react";
import { EmptyState } from "@/components/shared/EmptyState";
import { Button } from "@/components/ui/button";
import { useMemberMap } from "@/lib/hooks";
import { useRoute } from "@/lib/router";
import { viewIdForRoute } from "@/lib/saved-views";
import type { TaskFilters, ViewId } from "@/lib/ui-contract";
import { memberDirectory } from "@/lib/task-query";
import { activeFilterLabels } from "@/lib/view-options";
import { enterFilteredToZero } from "./filtered-to-zero";
import { QueryBar } from "./QueryBar";

export interface FilterChipsProps {
  /** Kept for the views that pass their v1 filters; the strip reads and writes the list's query itself. */
  filters?: TaskFilters;
  onChange?: (filters: TaskFilters) => void;
  /** The list this strip filters; defaults to the list the route shows. */
  view?: ViewId | null;
  resultCount?: { n: number; of: number };
}

/** The query bar (chips or query text) for the list on screen; nothing on a route that is no task list. */
export function FilterChips({ view, resultCount }: FilterChipsProps) {
  const route = useRoute();
  const id = view !== undefined ? view : viewIdForRoute(route.name, route.params);
  if (!id || id === "waiting") return null;
  return <QueryBar key={id} view={id} resultCount={resultCount} collapsible />;
}

export interface FilteredToZeroProps {
  filters: TaskFilters;
  onChange: (filters: TaskFilters) => void;
}

/** R28: every row is filtered out. Names the active filters and offers "Clear filters", which empties the query. */
export function FilteredToZero({ filters, onChange }: FilteredToZeroProps) {
  const members = useMemberMap();
  const names = activeFilterLabels(filters, memberDirectory(members.values()).memberLabel);
  useEffect(() => enterFilteredToZero(), []);
  return (
    <EmptyState
      title="No tasks match these filters"
      description={names.join(" · ")}
      action={
        <Button variant="outline" size="sm" onClick={() => onChange({})}>
          Clear filters
        </Button>
      }
    />
  );
}
