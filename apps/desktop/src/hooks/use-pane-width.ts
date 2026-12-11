import { useState, useSyncExternalStore } from "react";
import { usePersistentState } from "@/components/task/persistent";

const panes = {
  navigation: { key: "shards.sidebar.width", initial: 224, min: 180, max: 360, viewportShare: 0.25, direction: 1 },
  details: { key: "shards.detail.width", initial: 372, min: 280, max: 640, viewportShare: 0.38, direction: -1 },
} as const;

function subscribeViewport(notify: () => void) {
  window.addEventListener("resize", notify);
  return () => window.removeEventListener("resize", notify);
}

const viewportWidth = () => window.innerWidth;
const defaultViewport = () => 1280;

export function usePaneWidth(name: keyof typeof panes) {
  const { key, initial, min, max, viewportShare, direction } = panes[name];
  const viewport = useSyncExternalStore(subscribeViewport, viewportWidth, defaultViewport);
  const [stored, save] = usePersistentState<number>(key, initial);
  const [preview, setPreview] = useState<number | null>(null);
  const preferred = Number.isFinite(stored) ? stored : initial;
  // Bound both panes against the same viewport budget so they can be open together.
  const limit = Math.min(max, Math.max(initial, Math.floor(viewport * viewportShare)));
  const clamp = (width: number) => Math.round(Math.max(min, Math.min(limit, width)));
  const commit = (width: number) => {
    save(clamp(width));
    setPreview(null);
  };
  return { name, min, max: limit, width: clamp(preview ?? preferred), resizing: preview !== null, direction, setPreview, commit };
}
