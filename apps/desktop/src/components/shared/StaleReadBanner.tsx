import { useQueryClient, type Query, type QueryClient } from "@tanstack/react-query";
import { RotateCwIcon, TriangleAlertIcon } from "lucide-react";
import { useSyncExternalStore } from "react";
import { Banner } from "@/components/agent/primitives";
import { Button } from "@/components/ui/button";
import { isNotFound } from "@/lib/errors";
import { OPEN_ARGS } from "@/lib/hooks";
import { qk } from "@/lib/query";
import { CallError } from "@/lib/transport";

const isOffline = (e: unknown) => e instanceof CallError && e.offline;
const stale = (client: QueryClient) => (q: Query) => q.state.status === "error" && q.state.data !== undefined
  // OfflineBanner says it, but only while the tasks read is offline.
  && !(isOffline(q.state.error) && isOffline(client.getQueryState(qk.tasks.list(OPEN_ARGS))?.error))
  && !isNotFound(q.state.error);

/** A re-read failed over cached data: the view keeps what it has and says so here. */
export function StaleReadBanner() {
  const client = useQueryClient();
  const error = useSyncExternalStore(
    (changed) => client.getQueryCache().subscribe(changed),
    () => client.getQueryCache().findAll({ type: "active", predicate: stale(client) })[0]?.state.error ?? null,
    () => null,
  );
  if (!error) return null;
  return (
    <Banner
      tone="warning"
      className="mx-3 mb-2"
      icon={TriangleAlertIcon}
      action={
        <Button variant="outline" size="xs" onClick={() => void client.refetchQueries({ type: "active", predicate: stale(client) })}>
          <RotateCwIcon /> Retry
        </Button>
      }
    >
      Couldn’t refresh; showing what loaded before. {error.message}
    </Banner>
  );
}
