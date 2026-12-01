/**
 * The filter query of the list on screen, read and written wherever it lives: a regular list's
 * working state at `shards.view.<ViewId>` (shared with the view's own `useViewOptions`) or a saved
 * view's working copy. The query bar, the Filter menu and the Save view control all go through it.
 */
import { useCallback } from "react";
import { useStoredViewState } from "@/components/task/hooks";
import type { ViewStatePatch } from "@/components/task/useTaskTable";
import { useRoute } from "@/lib/router";
import { useSavedViewState, viewIdForRoute } from "@/lib/saved-views";
import type { ViewId } from "@/lib/ui-contract";
import { DEFAULT_VIEW_STATE, type ViewStateV2 } from "@/lib/view-state";

export interface ListQuery {
  /** `null` on a route that is not a task list. */
  view: ViewId | null;
  /** The working state (the defaults when there is no list). */
  state: ViewStateV2;
  /** The applied filter text, always a query that parses. */
  query: string;
  setQuery: (query: string) => void;
  setState: (patch: ViewStatePatch) => void;
}

/** `view` defaults to the list the current route shows. */
export function useListQuery(view?: ViewId | null): ListQuery {
  const route = useRoute();
  const id = view !== undefined ? view : viewIdForRoute(route.name, route.params);
  const savedId = id?.startsWith("view:") ? id.slice("view:".length) : "";
  const regular = useStoredViewState(id && !savedId ? id : null);
  const [working, setWorking] = useSavedViewState(savedId);
  const state = savedId ? (working ?? DEFAULT_VIEW_STATE) : regular.state;
  const regularSetQuery = regular.setQuery;
  const regularSetState = regular.setState;
  const setQuery = useCallback(
    (query: string) => (savedId ? setWorking((prev) => ({ ...prev, query })) : regularSetQuery(query)),
    [savedId, setWorking, regularSetQuery],
  );
  const setState = useCallback(
    (patch: ViewStatePatch) => (savedId ? setWorking((prev) => ({ ...prev, ...patch })) : regularSetState(patch)),
    [savedId, setWorking, regularSetState],
  );
  return { view: id, state, query: state.query, setQuery, setState };
}
