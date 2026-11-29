/** Shared wiring for the layouts of a task list (ttv/16): the sectioned engine model behind Table. */
import { useMemo } from "react";
import { sectionGroups } from "@/components/task/group-specs";
import type { TaskGroupSpec } from "@/components/task/TaskList";
import { useTaskViewModel, type TaskViewModel, type ViewStatePatch } from "@/components/task/useTaskTable";
import type { PipelineContext } from "@/lib/task-pipeline";
import type { Task } from "@/lib/types";
import type { ViewStateV2 } from "@/lib/view-state";

const NONE: TaskGroupSpec[] = [];

export interface SectionedModelArgs {
  /** `null` = Inbox. */
  project: string | null;
  tasks: Task[];
  completed?: Task[] | null;
  sections: string[];
  storageKey: string;
  state: ViewStateV2;
  setState: (patch: ViewStatePatch) => void;
  ctx: PipelineContext;
  /** Build rows only while the layout that reads them is on screen. */
  enabled: boolean;
}

/**
 * The engine model of a project-shaped list with the same delivered sections `SectionedList`
 * uses, for the Table layout. Idle (no rows) while `enabled` is false.
 */
export function useSectionedModel({ project, tasks, completed, sections, storageKey, state, setState, ctx, enabled }: SectionedModelArgs): { delivered: TaskGroupSpec[]; model: TaskViewModel<TaskGroupSpec> } {
  const delivered = useMemo(() => (enabled ? sectionGroups(tasks, sections, project, completed) : NONE), [enabled, tasks, sections, project, completed]);
  const engineCtx = useMemo(() => ({ ...ctx, sections }), [ctx, sections]);
  const model = useTaskViewModel<TaskGroupSpec>({ delivered, storageKey, state, setState, ctx: engineCtx });
  return { delivered, model };
}
