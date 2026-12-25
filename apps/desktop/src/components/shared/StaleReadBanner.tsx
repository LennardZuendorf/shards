import { useQueryClient, type Query } from "@tanstack/react-query";
import { RotateCwIcon, TriangleAlertIcon } from "lucide-react";
import { useSyncExternalStore } from "react";
import { Banner } from "@/components/agent/primitives";
import { Button } from "@/components/ui/button";
import { isNotFound } from "@/lib/errors";
import { CallError } from "@/lib/transport";

const stale = (q: Query) => q.state.status === "error" && q.state.data !== undefined
  && !(q.state.error instanceof CallError && q.state.error.offline) // OfflineBanner owns offline
  && !isNotFound(q.state.error);

/** A re-read failed over cached data: the view keeps what it has and says so here. */
export function StaleReadBanner() {
  const client = useQueryClient();
  const error = useSyncExternalStore(
    (changed) => client.getQueryCache().subscribe(changed),
    () => client.getQueryCache().findAll({ type: "active", predicate: stale })[0]?.state.error ?? null,
    () => null,
  );
  if (!error) return null;
  return (
    <Banner
      tone="warning"
      className="mx-3 mb-2"
      icon={TriangleAlertIcon}
      action={
        <Button variant="outline" size="xs" onClick={() => void client.refetchQueries({ type: "active", predicate: stale })}>
          <RotateCwIcon /> Retry
        </Button>
      }
    >
      Couldn’t refresh; showing what loaded before. {error.message}
    </Banner>
  );
}
