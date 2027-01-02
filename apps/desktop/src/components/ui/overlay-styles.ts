export const floatingSurface =
  "z-50 origin-(--transform-origin) rounded-lg bg-popover p-2.5 text-sm text-popover-foreground shadow-md ring-1 ring-border outline-hidden"

export const menuSurface = [
  "relative z-50 max-h-(--available-height) origin-(--transform-origin) overflow-x-hidden overflow-y-auto rounded-lg bg-popover/70 text-popover-foreground shadow-md ring-1 ring-border outline-none",
  "before:pointer-events-none before:absolute before:inset-0 before:-z-1 before:rounded-[inherit] before:backdrop-blur-2xl before:backdrop-saturate-150",
  "**:data-[slot$=-item]:focus:bg-foreground/10 **:data-[slot$=-item]:data-highlighted:bg-foreground/10 **:data-[slot$=-separator]:bg-foreground/5",
  "**:data-[slot$=-trigger]:focus:bg-foreground/10 **:data-[slot$=-trigger]:aria-expanded:bg-foreground/10!",
  "**:data-[variant=destructive]:focus:bg-foreground/10! **:data-[variant=destructive]:text-accent-foreground! **:data-[variant=destructive]:**:text-accent-foreground!",
].join(" ")

// Base UI owns the presence of centred modals. Animate UI v2's centered
// modal flips in 3D and blurs its content. Shards uses a small scale and fade.
export const modalBackdrop =
  "fixed inset-0 isolate z-50 bg-black/10 supports-backdrop-filter:backdrop-blur-xs motion-safe:transition-opacity motion-safe:duration-(--dur-base) motion-safe:ease-(--ease-out) motion-safe:data-starting-style:opacity-0 motion-safe:data-ending-style:opacity-0"

export const modalSurface =
  "fixed top-1/2 left-1/2 z-50 grid w-full -translate-x-1/2 -translate-y-1/2 gap-4 rounded-xl bg-popover p-4 text-popover-foreground ring-1 ring-border outline-none motion-safe:transition-[opacity,scale] motion-safe:duration-(--dur-base) motion-safe:ease-(--ease-out) motion-safe:data-starting-style:scale-[.98] motion-safe:data-ending-style:scale-[.98] motion-safe:data-starting-style:opacity-0 motion-safe:data-ending-style:opacity-0"

// Base UI 1.10 retains its keyboard focus and exit lifecycle for nested menus.
export const menuMotion =
  "motion-safe:transition-[opacity,scale] motion-safe:duration-(--dur-quick) motion-safe:ease-(--ease-out) motion-safe:data-starting-style:scale-[.98] motion-safe:data-ending-style:scale-[.98] motion-safe:data-starting-style:opacity-0 motion-safe:data-ending-style:opacity-0"

export const menuChoice =
  "relative flex cursor-default items-center gap-1.5 rounded-md py-1 pr-8 pl-1.5 text-sm outline-hidden select-none focus:bg-accent focus:text-accent-foreground data-inset:pl-7 data-disabled:pointer-events-none data-disabled:opacity-50 [&_svg:not([class*='size-'])]:size-4 [&_svg]:pointer-events-none [&_svg]:shrink-0"
