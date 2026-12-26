import type { ReactNode } from "react";
import { cn } from "@/lib/utils";

/**
 * Shared page header with a display title, optional icon, muted subtitle
 * and right-aligned actions. Pair it with `PAGE_WIDTH` (page-width.ts) so routes share one column rhythm.
 */
export function PageHeader({
  title,
  subtitle,
  actions,
  icon,
  className,
}: {
  title: ReactNode;
  subtitle?: ReactNode;
  actions?: ReactNode;
  icon?: ReactNode;
  className?: string;
}) {
  return (
    <div className={cn("mb-6 flex min-h-10 flex-wrap items-start gap-3", className)}>
      {/* A 26rem floor keeps the title and one-line subtitle readable; the toolbar wraps below instead of squeezing them. */}
      <div className="min-w-0 flex-[1_1_26rem]">
        <h1 className="flex items-center gap-2 font-heading text-(length:--text-page-title) leading-[1.05] font-medium tracking-[-0.04em] [&>svg]:size-6 [&>svg]:shrink-0">
          {icon}
          <span className="min-w-0 break-words [overflow-wrap:anywhere]">{title}</span>
        </h1>
        {subtitle && <div className={cn("mt-2 flex flex-wrap items-center gap-x-3 gap-y-1 font-mono text-xs text-muted-foreground", icon && "pl-8")}>{subtitle}</div>}
      </div>
      {actions && <div className="flex min-w-0 flex-wrap items-center gap-1 pt-0.5">{actions}</div>}
    </div>
  );
}
