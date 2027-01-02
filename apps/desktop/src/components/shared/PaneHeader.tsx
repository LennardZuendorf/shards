import type { ComponentProps } from "react";
import { cn } from "@/lib/utils";

export function PaneHeader({ className, ...props }: ComponentProps<"div">) {
  return <div className={cn("flex h-12 shrink-0 items-center gap-2 border-b px-4", className)} {...props} />;
}
