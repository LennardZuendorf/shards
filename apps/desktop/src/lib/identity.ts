import { hashString } from "./color";
import { PROJECT_ICONS, isProjectIcon, type ProjectIcon } from "./shards-icons";

/**
 * An agent's three glyphs: the notes, scratch and memories pieces of the mark as outlines on the
 * 24 grid. An agent gets one by a stable hash of its id.
 */
export const AGENT_GLYPHS = [
  "M9.4 4.5A3.9 3.9 0 0 0 5.5 8.4L5.5 18.9Q5.5 19.5 6.1 19.3L14 17.1Q14.6 16.9 14.8 16.4L18.2 10.7Q18.5 10.2 18.5 9.7L18.5 5.1Q18.5 4.5 17.9 4.5Z",
  "M4.5 11.5A4.7 4.7 0 0 0 9.2 16.3L18.8 16.3Q19.5 16.3 19.2 15.7L16 8.3Q15.7 7.7 15 7.9L5.1 10.7Q4.5 10.9 4.5 11.6Z",
  "M13.6 19.5A4.1 4.1 0 0 0 17.7 15.4L17.7 10.6Q17.7 10 17.2 9.7L10 4.8Q9.6 4.5 9.3 5L6.6 9.6Q6.3 10.1 6.5 10.6L10.3 19Q10.5 19.5 11.1 19.5Z",
] as const;
export function agentGlyphIndex(id: string): number { return hashString(id) % AGENT_GLYPHS.length; }
export function agentGlyph(id: string): string { return AGENT_GLYPHS[agentGlyphIndex(id)]; }
/** The default project shard: a stable hash of the project id. */
export function projectShard(id: string): ProjectIcon { return PROJECT_ICONS[hashString(id) % PROJECT_ICONS.length]; }
/** The shard to draw: a valid stored `icon`, else the hash default. */
export function resolveProjectIcon(id: string, icon?: unknown): ProjectIcon { return isProjectIcon(icon) ? icon : projectShard(id); }
