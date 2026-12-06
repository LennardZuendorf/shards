import type { KeyboardEvent } from "react";
import { ProjectShardIcon } from "@/components/shared/ShardsIcon";
import { PROJECT_ICONS, type ProjectIcon } from "@/lib/shards-icons";
import { cn } from "@/lib/utils";

/**
 * The eight project shards as a picker: one toggle button per shard (aria-label = its name). The
 * chosen one is raised with a 1px line-strong ring; pressing it again clears the choice. Arrow keys
 * move focus along the group; Tab enters on the chosen shard (or the first).
 */
export function ShardPicker({
  value,
  onChange,
  label = "Icon",
  className,
}: {
  value: ProjectIcon | null;
  onChange: (next: ProjectIcon | null) => void;
  label?: string;
  className?: string;
}) {
  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    const step = e.key === "ArrowRight" || e.key === "ArrowDown" ? 1 : e.key === "ArrowLeft" || e.key === "ArrowUp" ? -1 : 0;
    if (!step) return;
    const buttons = Array.from(e.currentTarget.querySelectorAll<HTMLButtonElement>("button[data-shard-option]"));
    const at = buttons.indexOf(document.activeElement as HTMLButtonElement);
    if (at < 0) return;
    e.preventDefault();
    buttons[(at + step + buttons.length) % buttons.length]?.focus();
  };
  const tabbable = value ?? PROJECT_ICONS[0];
  return (
    <div role="group" aria-label={label} onKeyDown={onKeyDown} className={cn("flex flex-wrap items-center gap-1", className)}>
      {PROJECT_ICONS.map((name) => {
        const on = value === name;
        return (
          <button
            key={name}
            type="button"
            data-shard-option=""
            aria-label={name}
            aria-pressed={on}
            tabIndex={tabbable === name ? 0 : -1}
            onClick={() => onChange(on ? null : name)}
            className={cn(
              "inline-flex size-8 items-center justify-center rounded-lg text-muted-foreground transition-colors duration-[120ms] ease-out outline-none hover:bg-secondary/55 hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring",
              on && "bg-secondary text-foreground ring-1 ring-line-strong",
            )}
          >
            <ProjectShardIcon name={name} size={20} />
          </button>
        );
      })}
    </div>
  );
}
