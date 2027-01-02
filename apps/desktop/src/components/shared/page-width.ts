const TASK_PAGE = "@container/view w-full px-(--task-gutter) pb-10";
const TASK_TOP = "pt-7 sm:pt-9";

/** Page column widths: `list` for reading columns (task lists), `wide` for dashboards and grids. */
export const PAGE_WIDTH = {
  list: "mx-auto w-full max-w-[860px] px-(--task-gutter) pt-6 pb-10 sm:pt-8",
  wide: "mx-auto w-full max-w-[1180px] px-(--task-gutter) pt-6 pb-10 sm:pt-8",
  /** The task-view column (TaskView): Agents shares its left edge and gutter. */
  task: `${TASK_PAGE} ${TASK_TOP} max-w-[1104px]`,
  taskWide: `${TASK_PAGE} ${TASK_TOP} max-w-none`,
  taskFocus: `${TASK_PAGE} mx-auto max-w-[700px] pt-10 sm:pt-16`,
} as const;
