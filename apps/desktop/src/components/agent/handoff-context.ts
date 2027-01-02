import { createContext, useContext } from "react";
import type { TaskSource } from "./handoff-draft";

interface HandoffEntry {
  role?: string;
  task?: TaskSource;
}

export const HandoffContext = createContext<(entry?: HandoffEntry) => void>(() => {});

export function useOpenHandoff() {
  return useContext(HandoffContext);
}
