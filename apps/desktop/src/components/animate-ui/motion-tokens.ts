import type { Transition } from "motion/react"

// Match the desktop design tokens in styles/flint.css.
const easeOut = [0.2, 0, 0, 1] as const

export const TRANSITION_FAST = { type: "tween", duration: 0.12, ease: easeOut } satisfies Transition
export const TRANSITION_PANEL = { type: "tween", duration: 0.2, ease: easeOut } satisfies Transition
export const TRANSITION_INSTANT = { duration: 0 } satisfies Transition
