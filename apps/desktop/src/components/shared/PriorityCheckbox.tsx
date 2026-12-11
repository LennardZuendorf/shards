import { type KeyboardEvent, type MouseEvent } from "react";
import { cn } from "@/lib/utils";
import { priorityMeta } from "@/lib/priority";

export interface PriorityCheckboxProps {
  priority: string | null | undefined;
  checked: boolean;
  cancelled?: boolean;
  onCheckedChange?: (checked: boolean) => void;
  disabled?: boolean;
  size?: "sm" | "md";
  className?: string;
  "aria-label"?: string;
  /** Recurring tasks show a dashed ring hint. */
  recurring?: boolean;
}

/**
 * Round checkbox: a neutral priority ring, a check preview on hover, and a plain 120ms state
 * change when checked (no overshoot, no celebration). Unset priority → neutral ring.
 */
export function PriorityCheckbox({
  priority,
  checked,
  cancelled = false,
  onCheckedChange,
  disabled,
  size = "md",
  className,
  recurring,
  ...rest
}: PriorityCheckboxProps) {
  const m = priority ? priorityMeta(priority) : null;
  const tinted = m && m.value !== "low";
  const toggle = (e: MouseEvent | KeyboardEvent) => {
    e.stopPropagation();
    if (disabled) return;
    onCheckedChange?.(!checked);
  };
  return (
    <button
      type="button"
      role="checkbox"
      aria-checked={checked}
      aria-label={rest["aria-label"] ?? (checked ? "Mark as not done" : "Complete task")}
      disabled={disabled}
      onClick={toggle}
      onKeyDown={(e) => {
        if (e.key === " " || e.key === "Enter") {
          e.preventDefault();
          toggle(e);
        }
      }}
      className={cn(
        "group/check relative inline-flex shrink-0 items-center justify-center rounded-full border-[1.5px] transition-[background-color,border-color] duration-(--dur-quick) outline-none",
        "focus-visible:ring-3 focus-visible:ring-ring disabled:cursor-not-allowed disabled:opacity-50",
        size === "sm" ? "size-4" : "size-[18px]",
        // Open = hollow circle (priority only changes the neutral ring weight); done = green fill and contrasting check.
        tinted ? m.border : "border-input",
        recurring && !checked && "border-dashed",
        checked && (cancelled ? "border-foreground bg-foreground" : "border-(--sh-complete) bg-(--sh-complete)"),
        className,
      )}
    >
      <svg
        viewBox="0 0 24 24"
        aria-hidden
        className={cn(
          "pointer-events-none size-[70%] fill-none stroke-[3.2] [stroke-linecap:round] [stroke-linejoin:round]",
          checked
            ? cancelled ? "stroke-primary-foreground opacity-100" : "stroke-(--sh-on-complete) opacity-100"
            : cn("opacity-0 group-hover/check:opacity-100", tinted ? m.stroke : "stroke-muted-foreground"),
          "transition-opacity duration-(--dur-quick)",
        )}
      >
        <path d="M5 12.5l4.5 4.5L19 7.5" />
      </svg>
    </button>
  );
}
