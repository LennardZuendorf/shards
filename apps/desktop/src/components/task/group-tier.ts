/** Header tiers of the task list (ttv/11): how a group header looks at each depth of a nested grouping. */

export type GroupHeaderTier = "flat" | "pill" | "sub" | "subsub";

/** The tier of a group at `depth` (0 is outermost) in a list that is `nested` (more than one level). */
export function headerTier(depth: number, nested: boolean): GroupHeaderTier {
  if (!nested) return "flat";
  return depth <= 0 ? "pill" : depth === 1 ? "sub" : "subsub";
}

/** Space a group's frame keeps above itself. */
export function frameClass(tier: GroupHeaderTier, titled: boolean): string {
  if (!titled) return "";
  switch (tier) {
    case "flat":
      return "mt-6 first:mt-0";
    case "pill":
      return "mt-5 first:mt-0";
    default:
      return "mt-1";
  }
}
