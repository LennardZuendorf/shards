import type { ComponentProps } from "react";
import { Input } from "@/components/ui/input";
import { cn } from "@/lib/utils";
import { Kbd } from "./Kbd";
import { ShardsGlyph } from "./ShardsIcon";

export function FilterInput({
  shortcut,
  wrapperClassName,
  className,
  ...props
}: ComponentProps<"input"> & {
  "aria-label": string;
  shortcut?: string;
  wrapperClassName?: string;
}) {
  return (
    <label className={cn("relative block", wrapperClassName)}>
      <ShardsGlyph.search aria-hidden className="pointer-events-none absolute top-1/2 left-2 size-3.5 -translate-y-1/2 text-muted-foreground" />
      <Input
        className={cn(
          "rounded-[10px] border-0 bg-muted/65 pl-7 text-[13px] focus-visible:ring-2 md:text-[13px] dark:bg-muted/65",
          shortcut && "pr-8",
          className,
        )}
        {...props}
      />
      {shortcut && <Kbd keys={shortcut} className="pointer-events-none absolute top-1/2 right-1.5 -translate-y-1/2" />}
    </label>
  );
}
