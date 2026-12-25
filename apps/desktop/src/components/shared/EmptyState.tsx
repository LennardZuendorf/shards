import type { IconComponent } from "./ShardsIcon";
import type { ReactNode } from "react";
import { cn } from "@/lib/utils";

export interface EmptyStateProps {
  /** Optional status icon. */
  icon?: IconComponent;
  /** One sentence of fact. */
  title: string;
  description?: ReactNode;
  /** One real action. */
  action?: ReactNode;
  className?: string;
  /** Smaller variant for panes and popovers. */
  compact?: boolean;
  /** Render the title as the page heading, for a view that is nothing but this state. */
  heading?: boolean;
  /** Kept for existing callers: every tone is neutral. */
  tone?: "brand" | "success" | "muted";
}

export function EmptyState({ icon: Icon, title, description, action, className, compact, heading }: EmptyStateProps) {
  const Title = heading ? "h1" : "div";
  return (
    <div data-empty-state="" className={cn("flex flex-col items-center justify-center text-center", compact ? "gap-2 py-6" : "gap-3 py-10", className)}>
      {Icon ? (
        <Icon aria-hidden className={cn("text-muted-foreground", compact ? "size-5" : "size-6")} />
      ) : null}
      <Title className={cn("font-medium tracking-tight text-foreground", compact ? "text-sm" : "text-base")}>{title}</Title>
      {description && <div className={cn("max-w-sm text-muted-foreground", compact ? "text-xs" : "text-sm")}>{description}</div>}
      {action && <div className="mt-2 flex items-center gap-2">{action}</div>}
    </div>
  );
}
