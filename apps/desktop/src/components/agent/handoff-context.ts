import { createContext, useContext } from "react";
import type { TaskSource } from "./handoff-draft";

interface HandoffEntry {
  role?: string;
  task?: TaskSource;
}

export const HandoffContext = createContext({
  open: (_entry?: HandoffEntry) => {},
  label: "Prepare handoff",
});
export const useHandoffLabel = () => useContext(HandoffContext).label;

export function useOpenHandoff() {
  return useContext(HandoffContext).open;
}
