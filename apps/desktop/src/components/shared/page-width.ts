/** Page column widths: `list` for reading columns (task lists), `wide` for dashboards and grids. */
export const PAGE_WIDTH = {
  list: "mx-auto w-full max-w-[860px] px-(--task-gutter) pt-6 pb-10 sm:pt-8",
  wide: "mx-auto w-full max-w-[1180px] px-(--task-gutter) pt-6 pb-10 sm:pt-8",
  /** The task-view column (TaskView): Agents shares its left edge and gutter. */
  task: "@container/view mx-auto w-full max-w-[940px] px-(--task-gutter) pt-7 pb-10 sm:pt-9",
} as const;
