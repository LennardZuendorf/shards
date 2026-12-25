import { useQueryClient } from "@tanstack/react-query";
import { useSyncExternalStore } from "react";
import { ProjectShardIcon } from "@/components/shared/ShardsIcon";
import { resolveProjectIcon } from "@/lib/identity";
import { qk } from "@/lib/query";
import type { Project } from "@/lib/types";
import { cn } from "@/lib/utils";

/**
 * The project marker: the project's shard icon (stored `icon`, else a stable hash of the id) in a
 * neutral muted colour. Pass `icon` when the project is at hand; otherwise it is looked up. 16px in rows and nav, 14 compact. The stored `color` is ignored.
 */
export function ProjectDot({
  id,
  icon,
  size = 16,
  className,
}: {
  id: string;
  icon?: string | null;
  size?: 14 | 16;
  /** Kept for older call sites; the marker never uses it. */
  color?: string | null;
  className?: string;
}) {
  return icon !== undefined ? <ProjectShardIcon name={resolveProjectIcon(id, icon)} size={size} className={cn("text-muted-foreground", className)} /> : <LookedUp id={id} size={size} className={className} />;
}

/** No explicit `icon`: read the project's stored one from the projects cache (never fetches). */
function LookedUp({ id, size, className }: { id: string; size: 14 | 16; className?: string }) {
  // Subscribes to the cache without creating a query, which would need a queryFn.
  const client = useQueryClient();
  const projects = useSyncExternalStore(
    (onChange) => client.getQueryCache().subscribe(onChange),
    () => client.getQueryData<Project[]>(qk.host.projects),
    () => undefined,
  );
  return <ProjectShardIcon name={resolveProjectIcon(id, projects?.find((p) => p.id === id)?.icon)} size={size} className={cn("text-muted-foreground", className)} />;
}
