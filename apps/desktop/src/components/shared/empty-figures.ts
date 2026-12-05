import type { EmptyArt } from "./EmptyState";
import type { FigureSpec } from "./EmptyFigure";

/** Hairline figure per screen; a state with no entry keeps the static art. */
export const FIGURES: Partial<Record<EmptyArt, FigureSpec>> = {
  tasks: { name: "riffle", label: "A tray of cards, none picked" },
  inbox: { name: "drawer", label: "An empty drawer" },
  waiting: { name: "relay", label: "A hub with branches of tiles" },
  completed: { name: "plot", label: "A bar chart at zero" },
  agents: { name: "hub", label: "A hub with tiles, none claimed" },
  notes: { name: "loupe", label: "A blank ruled sheet under a loupe" },
  memories: { name: "stack", label: "A stack of frames" },
  scratch: { name: "terminal", label: "A terminal window with no history" },
  search: { name: "query", label: "A question mark" },
  filters: { name: "sieve", label: "Stacked sieves, nothing caught" },
  project: { name: "rebuild", label: "A tree of dependent tiles" },
};
