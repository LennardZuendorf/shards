import { useShouldReduceMotion } from "@animate-ui/react/utils/motion"
import type { Transition } from "motion/react"
import {
  TRANSITION_FAST,
  TRANSITION_INSTANT,
  TRANSITION_PANEL,
} from "@/components/animate-ui/motion-tokens"

export function useUiTransition(kind: "control" | "panel" = "control"): Transition {
  const reduced = useShouldReduceMotion()
  if (reduced) return TRANSITION_INSTANT
  return kind === "panel" ? TRANSITION_PANEL : TRANSITION_FAST
}

// Keep the first painted frame visible under reduced motion. Animate UI still
// has a zero-duration entry target from opacity 0 before its first update.
export const instantPopupOpacity = "motion-reduce:opacity-100!"
