/** What a saved view's query needs to run against the loaded tasks: the acting human, projects, members and a fresh `now`. */
import { useMemo } from "react";
import { useActingMe, useOpenIds } from "@/components/task/hooks";
import { useMemberMap, useProjects, useTasks } from "@/lib/hooks";
import { useTodayKey } from "@/lib/now";
import type { QueryContext } from "@/lib/task-query";
import type { GroupContext } from "@/lib/task-dimensions";

export function useViewQueryContext(): { query: QueryContext; group: GroupContext } {
  const { data: projects } = useProjects();
  const members = useMemberMap();
  const me = useActingMe();
  const openIds = useOpenIds();
  const todayKey = useTodayKey();
  const { data: tasks } = useTasks();
  return useMemo(() => {
    const now = new Date();
    const list = (projects ?? []).map((p) => ({ id: p.id, title: p.title }));
    const byName = new Map<string, string>();
    for (const m of members.values()) byName.set(m.name.toLowerCase(), m.id);
    const counts = new Map<string, number>();
    for (const t of tasks ?? []) for (const tag of t.tags) counts.set(tag, (counts.get(tag) ?? 0) + 1);
    const labels = [...counts.entries()].sort((a, b) => b[1] - a[1] || a[0].localeCompare(b[0], "en")).map(([name]) => name);
    const query: QueryContext = {
      now,
      me,
      openIds,
      projects: list,
      resolveMember: (name) => byName.get(name.toLowerCase()) ?? null,
      members: [...members.values()].map((m) => m.name),
      labels,
    };
    const group: GroupContext = { now, projects: list, memberName: (id) => members.get(id)?.name ?? id, openIds };
    return { query, group };
    // todayKey: a new day re-buckets due terms.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [projects, members, me, openIds, tasks, todayKey]);
}
