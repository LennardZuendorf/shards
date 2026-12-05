import type { MemberKind } from "@/lib/types";

/** Stable FNV-1a hash of an id (palette picks, project dots). */
export function hashString(s: string): number {
  let h = 0x811c9dc5;
  for (let i = 0; i < s.length; i++) {
    h ^= s.charCodeAt(i);
    h = Math.imul(h, 0x01000193);
  }
  return h >>> 0;
}

/**
 * A hue for an id, from a curated set of well-separated hues (no muddy olive/khaki band), so
 * neighbouring projects, labels and agents stay distinguishable in both themes.
 */
const HUES = [20, 45, 65, 140, 165, 190, 215, 240, 262, 290, 315, 345];
export function hueFromString(s: string): number {
  return HUES[hashString(s) % HUES.length];
}

/** Named project colors (Todoist-ish palette) → CSS vars defined in flint.css. Unknown names pass through as CSS. */
const NAMED: Record<string, string> = {
  red: "var(--project-red)",
  orange: "var(--project-orange)",
  yellow: "var(--project-yellow)",
  green: "var(--project-green)",
  teal: "var(--project-teal)",
  sky: "var(--project-sky)",
  blue: "var(--project-blue)",
  violet: "var(--project-violet)",
  purple: "var(--project-purple)",
  pink: "var(--project-pink)",
  gray: "var(--project-gray)",
  grey: "var(--project-grey)",
};

const PROJECT_PALETTE = ["blue", "green", "orange", "violet", "pink", "teal", "red", "yellow"] as const;

/**
 * Give every project without a configured `color` a distinct named palette color. Each starts
 * from its id's hash and steps past colors already taken (explicit ones first, then ids in
 * sorted order), so a project keeps its color unless a collision forces a neighbour.
 */
export function withProjectColors<T extends { id: string; color?: string | null }>(projects: T[]): T[] {
  const used = new Set(projects.flatMap((p) => (p.color ? [p.color.toLowerCase()] : [])));
  const assigned = new Map<string, string>();
  const open = projects.filter((p) => !p.color).map((p) => p.id).sort();
  for (const id of open) {
    let i = hashString(id) % PROJECT_PALETTE.length;
    for (let k = 0; k < PROJECT_PALETTE.length && used.has(PROJECT_PALETTE[i]); k++) i = (i + 1) % PROJECT_PALETTE.length;
    assigned.set(id, PROJECT_PALETTE[i]);
    used.add(PROJECT_PALETTE[i]);
  }
  return projects.map((p) => (p.color ? p : { ...p, color: assigned.get(p.id) ?? null }));
}

/** CSS color for a project (user data keeps its colour): explicit color (named or CSS) wins, else a hashed hue. */
export function entityColor(id: string, color?: string | null): string {
  if (color) return NAMED[color.toLowerCase()] ?? color;
  return `oklch(var(--project-l) var(--project-c) ${hueFromString(id)})`;
}

/** Fill and text colour for an avatar (CSS values). */
export interface AvatarFill {
  background: string;
  foreground: string;
}

/**
 * Avatar colours (design.md § Colors, Identity): shape is the signal, not hue. A human is a
 * neutral circle (`--identity-human-fill`, foreground initials); an agent is inverted
 * (`--identity-agent-fill` = primary, primary-foreground glyph). A `[[members]].color` overrides
 * the fill for operators who want colour; nothing is derived from the id any more.
 */
export function avatarFill(member: { kind?: MemberKind | null; color?: string | null }): AvatarFill {
  if (member.color) return { background: NAMED[member.color.toLowerCase()] ?? member.color, foreground: "var(--sh-on-color)" };
  return member.kind === "agent"
    ? { background: "var(--identity-agent-fill)", foreground: "var(--primary-foreground)" }
    : { background: "var(--identity-human-fill)", foreground: "var(--foreground)" };
}

/** Avatar shape class: humans are circles, agents rounded squares (shape is the identity signal). */
export function avatarShape(kind?: MemberKind | null): string {
  return kind === "agent" ? "rounded-sm" : "rounded-full";
}

/** Initials from a display name or id: two words → two letters ("claude-code" → "CC"), one word → one ("lennard" → "L"). */
export function initials(nameOrId: string): string {
  const words = nameOrId
    .replace(/[_.@-]+/g, " ")
    .trim()
    .split(/\s+/)
    .filter(Boolean);
  if (words.length >= 2) return (words[0][0] + words[1][0]).toUpperCase();
  const w = words[0] ?? "?";
  return w.slice(0, 1).toUpperCase();
}
