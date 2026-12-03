// @vitest-environment jsdom
/**
 * R35: the saved-view query bar is a picker. An archived project must not be offered by `#`, and a
 * tag that survives only on an archived project's tasks must not be offered by `@` — the same rule
 * the sidebar's label list follows. Resolution and grouping still see every project, so a saved
 * view may keep filtering on one.
 */
import { act, useEffect } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Task } from "@/lib/types";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const mk = (id: string, over: Partial<Task>): Task =>
  ({ id, type: "task", title: id, tags: [], status: "open", priority: "normal", owner: null, claimed_by: null, project: null, blocks: [], blocked_by: [], created: "2026-11-01T00:00:00Z", updated: "2026-11-01T00:00:00Z", ...over }) as Task;

const env = vi.hoisted(() => ({
  projects: [] as { id: string; title: string; archived?: boolean; open_count?: number }[],
  tasks: [] as unknown[],
}));

vi.mock("@/lib/hooks", () => ({
  useProjects: () => ({ data: env.projects }),
  useTasks: () => ({ data: env.tasks }),
  useMemberMap: () => new Map(),
  useMe: () => "lennard",
}));

import { suggest } from "@/lib/task-query";
import { useViewQueryContext } from "./use-view-query";

let root: Root | null = null;
let host: HTMLElement | null = null;

type ViewQueryContext = ReturnType<typeof useViewQueryContext>;

function Probe({ onCtx }: { onCtx: (c: ViewQueryContext) => void }) {
  const ctx = useViewQueryContext();
  useEffect(() => {
    onCtx(ctx);
  }, [ctx, onCtx]);
  return null;
}

beforeEach(() => {
  host = document.createElement("div");
  document.body.append(host);
  root = createRoot(host);
});

afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
  root = null;
});

describe("R35 — the query bar's # and @ vocabulary is a picker", () => {
  it("hides an archived project and its labels, but still resolves the project", () => {
    env.projects = [
      { id: "p-live", title: "Garden", open_count: 1 },
      { id: "p-old", title: "Old launch", archived: true, open_count: 1 },
    ];
    env.tasks = [
      mk("t1", { project: "p-live", tags: ["live-tag"] }),
      mk("t2", { project: "p-old", tags: ["old-tag"] }),
    ];
    let ctx: ViewQueryContext | null = null;
    act(() => root!.render(<Probe onCtx={(c) => (ctx = c)} />));
    const q = ctx!;
    expect(suggest("#", 1, q.query).map((s) => s.label)).toEqual(["Garden"]);
    expect(suggest("@", 1, q.query).map((s) => s.label)).toEqual(["live-tag"]);
    // Resolution keeps the full list: a saved view may still filter on the archived project.
    expect(q.query.projects?.map((p) => p.id)).toEqual(["p-live", "p-old"]);
    // Grouping also keeps it, so its tasks keep their project label.
    expect(q.group.projects?.map((p) => p.id)).toEqual(["p-live", "p-old"]);
  });
});
