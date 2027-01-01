import type { ComponentProps } from "react";
import { cn } from "@/lib/utils";

export function WorkspacePanes({ className, ...props }: ComponentProps<"div">) {
  return <div className={cn("flex h-full min-h-0 gap-2 bg-(--sh-frame)", className)} {...props} />;
}

export function WorkspacePane({
  as: Element = "div",
  surface = "card",
  className,
  ...props
}: ComponentProps<"div"> & { as?: "aside" | "div"; surface?: "card" | "plain" }) {
  return (
    <Element
      className={cn("min-w-0", surface === "card" && "overflow-hidden rounded-(--radius-sheet) bg-card", className)}
      {...props}
    />
  );
}

export function WorkspaceDetailPane({
  docked,
  surface = "card",
  className,
  ...props
}: ComponentProps<"div"> & { docked: boolean; surface?: "card" | "plain" }) {
  return (
    <WorkspacePane
      as="aside"
      surface={surface}
      className={cn(
        "flex flex-col",
        docked ? "w-[372px] shrink-0" : "flex-1",
        surface === "plain" && (docked ? "border-l bg-background" : "bg-background"),
        className,
      )}
      {...props}
    />
  );
}
