import { cn } from "@/lib/utils";
import { avatarFill, avatarShape, initials } from "@/lib/color";
import { agentGlyph } from "@/lib/identity";
import { guessMemberKind } from "@/lib/api/host";
import { useMemberMap } from "@/lib/hooks";
import type { MemberKind } from "@/lib/types";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";

export type AvatarSize = "xs" | "sm" | "md" | "lg";

const SIZE: Record<AvatarSize, { box: string; text: string; icon: string }> = {
  xs: { box: "size-4", text: "text-xs", icon: "size-2.5" },
  sm: { box: "size-5", text: "text-xs", icon: "size-3" },
  md: { box: "size-7", text: "text-xs", icon: "size-4" },
  lg: { box: "size-10", text: "text-sm", icon: "size-5" },
};

export interface AvatarProps {
  id: string;
  name?: string | null;
  kind?: MemberKind;
  /** Explicit CSS color (`[[members]].color`); otherwise the neutral identity fill. */
  color?: string | null;
  /** `data:` URL of the member's custom PNG: square r6 for agents, circle for people. */
  avatar?: string | null;
  size?: AvatarSize;
  className?: string;
  /** Show a tooltip with the name and kind. */
  tooltip?: boolean;
  /** Pulse ring (agent currently working). */
  active?: boolean;
}

/**
 * Brand v3 identity: agents are a square r6 tile with a line-shard glyph (chosen by a stable hash
 * of the id) or the member's PNG; people are circles with initials or their PNG. Fills are
 * neutral; a configured colour is only an outline.
 */
export function Avatar({ id, name, kind, color, avatar, size = "sm", className, tooltip = false, active }: AvatarProps) {
  const k = kind ?? guessMemberKind(id);
  const s = SIZE[size];
  const fill = avatarFill({ kind: k, color });
  const display = name || id;
  const node = (
    <span
      data-kind={k}
      data-avatar={avatar ? "custom" : k === "agent" ? "glyph" : "initials"}
      // Configured member color is runtime user data, used only as an optional outline.
      style={fill.outline ? { outlineColor: fill.outline } : undefined}
      role="img"
      aria-label={`${display} (${k})`}
      className={cn(
        "relative inline-flex shrink-0 items-center justify-center bg-muted font-mono font-medium text-foreground select-none ring-1",
        s.box,
        avatarShape(k),
        k === "agent" ? "ring-[var(--sh-line-strong)]" : "ring-[var(--sh-line)]",
        fill.outline && "outline outline-1 outline-offset-1",
        active && "after:absolute after:-inset-0.75 after:animate-pulse-dot after:rounded-[inherit] after:border after:border-[var(--sh-line-strong)]",
        className,
      )}
    >
      {avatar ? (
        <img src={avatar} alt="" className="size-full rounded-[inherit] object-cover" />
      ) : k === "agent" ? (
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth={1.5} strokeLinejoin="round" strokeLinecap="round" className={cn("text-muted-foreground", s.icon)} aria-hidden>
          <path d={agentGlyph(id)} />
        </svg>
      ) : (
        <span className={cn("leading-none", s.text)}>{initials(display)}</span>
      )}
    </span>
  );
  if (!tooltip) return node;
  return (
    <Tooltip>
      <TooltipTrigger asChild>{node}</TooltipTrigger>
      <TooltipContent side="top" className="text-xs">
        {display}
        <span className="ml-1 opacity-60">{k === "agent" ? "· agent" : ""}</span>
      </TooltipContent>
    </Tooltip>
  );
}

/** Avatar for a member id, resolved through `host_members` (name, kind, color). */
export function MemberAvatar({ id, ...rest }: Omit<AvatarProps, "name" | "kind" | "color" | "avatar">) {
  const m = useMemberMap().get(id);
  return <Avatar id={id} name={m?.name} kind={m?.kind} color={m?.color} avatar={m?.avatar} {...rest} />;
}

/** Overlapping stack of avatars (owner + delegate, project members). */
export function AvatarStack({ ids, size = "sm", max = 3 }: { ids: string[]; size?: AvatarSize; max?: number }) {
  const shown = ids.slice(0, max);
  const rest = ids.length - shown.length;
  return (
    <span className="inline-flex items-center -space-x-1.5">
      {shown.map((id) => (
        <MemberAvatar key={id} id={id} size={size} tooltip />
      ))}
      {rest > 0 && (
        <span className={cn("inline-flex items-center justify-center rounded-full bg-muted text-xs font-medium text-muted-foreground ring-1 ring-[var(--sh-line)]", SIZE[size].box)}>
          +{rest}
        </span>
      )}
    </span>
  );
}
