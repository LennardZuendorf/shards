/** What a saved view's query needs to run against the loaded tasks: the acting human, projects, members and a fresh `now`. */
import { useMemo } from "react";
import { useActingMe, useOpenIds } from "@/components/task/hooks";
import { useMemberMap, useProjects, useTasks } from "@/lib/hooks";
import { workingSetOf } from "@/lib/archive";
import { labelCounts } from "@/lib/scope";
import { useTodayKey } from "@/lib/now";
import { memberDirectory, type QueryContext } from "@/lib/task-query";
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
    // The full list stays for resolution and grouping; `archived` rides along so the `#` picker can
    // hide it (R35), exactly as the sidebar and palette do.
    const list = (projects ?? []).map((p) => ({ id: p.id, title: p.title, archived: p.archived }));
    const directory = memberDirectory(members.values());
    // Labels offered by `@` are the sidebar's: no tag that lives only on an archived project's task.
    const counts = labelCounts(workingSetOf(tasks ?? [], projects, "label:").tasks);
    const labels = [...counts.entries()].sort((a, b) => b[1] - a[1] || a[0].localeCompare(b[0], "en")).map(([name]) => name);
    const query: QueryContext = {
      now,
      me,
      openIds,
      projects: list,
      resolveMember: directory.resolveMember,
      members: [...members.values()].map((m) => ({ name: m.name || m.id, ref: directory.memberRef(m.id) })),
      labels,
    };
    const group: GroupContext = { now, projects: list, memberName: directory.memberName, openIds };
    return { query, group };
    // todayKey: a new day re-buckets due terms.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [projects, members, me, openIds, tasks, todayKey]);
}
