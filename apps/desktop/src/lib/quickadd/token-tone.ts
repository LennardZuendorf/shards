import type { TokenKind } from "./parse";

/**
 * Inline quick-add token classes (brand v3). A parsed token is a chip: a 1px line-strong outline
 * around neutral text (no fill, no layout change, so the overlay stays aligned with the caret).
 * Only a deadline is carnelian, since an error or a hard date is the one accent allowed.
 */
const CHIP = "rounded-sm ring-1 ring-inset ring-(--sh-line-strong)";
export const TOKEN_CLS: Record<TokenKind, string> = {
  project: `text-foreground ${CHIP}`,
  section: `text-muted-foreground ${CHIP}`,
  label: `text-muted-foreground ${CHIP}`,
  priority: `text-priority-urgent ${CHIP}`,
  owner: `text-foreground ${CHIP}`,
  due: `text-info ${CHIP}`,
  recur: `text-info ${CHIP}`,
  deadline: "text-danger rounded-sm ring-1 ring-inset ring-danger/60",
};
