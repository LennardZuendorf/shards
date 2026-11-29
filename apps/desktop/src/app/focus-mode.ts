import { useSyncExternalStore } from "react";
import type { RouteName } from "@/lib/router";
import type { ViewLayout } from "@/lib/view-state";

/** Focus narrows the canvas to one reading column, so only a List layout on a task route takes it. */
export function canFocus(route: RouteName, layout: ViewLayout): boolean {
  return layout === "list" && ["inbox", "today", "upcoming", "project", "label"].includes(route);
}

/** View registration, not sidebar preference, owns temporary Focus eligibility. */
export function createFocusModeStore() {
  let active = false, eligible = false, destination = "", generation = 0;
  const listeners = new Set<() => void>();
  const emit = () => listeners.forEach(fn => fn());
  const subscribe = (fn: () => void) => { listeners.add(fn); return () => { listeners.delete(fn); }; };
  const set = (next: boolean) => {
    const value = next && eligible;
    if (value !== active) { active = value; emit(); }
  };
  return {
    subscribe, getSnapshot: () => active, getEligibleSnapshot: () => eligible,
    use: () => useSyncExternalStore(subscribe, () => active, () => false),
    useEligible: () => useSyncExternalStore(subscribe, () => eligible, () => false),
    set, toggle: () => set(!active),
    registerView(routeKey: string, allowed: boolean) {
      const token = ++generation;
      if (destination !== routeKey || !allowed) active = false;
      destination = routeKey; eligible = allowed; emit();
      return () => {
        if (token !== generation) return;
        destination = ""; eligible = false; active = false; emit();
      };
    },
  };
}
export const focusModeStore = createFocusModeStore();
