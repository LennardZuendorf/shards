import type { RouteName } from "@/lib/router";

/** The `shards` verb a palette command stands for, shown right-aligned in mono. Only obvious equivalents. */
export const PALETTE_CLI = {
  addTask: "shards task new",
  takeBack: "shards task release",
  handoff: "shards task update --owner",
  searchEverywhere: "shards search",
} as const;

/** Go-to routes that have a read verb. Routes with no verb (Waiting, Agents, Settings) show none. */
export const ROUTE_CLI: Partial<Record<RouteName, string>> = {
  inbox: "shards task list",
  today: "shards task list",
  upcoming: "shards task list",
  completed: "shards task list",
  search: "shards search",
  notes: "shards note list",
  memories: "shards memory list",
  scratch: "shards scratch list",
};
