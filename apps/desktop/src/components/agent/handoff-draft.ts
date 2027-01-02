import type { AgentRole, HostStatus, Task } from "@/lib/types";
import { splitBody } from "@/components/task/model";

export const ASSISTANT = "Shards Assistant";
export const MODES = ["Ask", "Research", "Review"] as const;
export type HandoffMode = (typeof MODES)[number];
const MODE_PROMPTS: Record<HandoffMode, string> = {
  Ask: "Answer the question directly.",
  Research: "Investigate the question and cite your sources.",
  Review: "Prioritize concrete findings and explain their impact.",
};
export type TaskSource = Pick<Task, "id" | "title" | "body">;

export interface TaskExcerpt {
  id: string;
  title: string;
  excerpt: string;
}

export interface HandoffDraft {
  mode: HandoffMode;
  message: string;
  skills: string[];
  task: TaskExcerpt | null;
}

export const EMPTY_DRAFT: HandoffDraft = { mode: "Ask", message: "", skills: [], task: null };

// The null role denotes the built-in Assistant independently of any folder name.
export function handoffDraftKey(status: HostStatus, role: string | null): string {
  return JSON.stringify([status.vault, status.desktop_workspace ?? null, status.config_path, status.me, status.agents_dir ?? null, role]);
}

export function draftBelongsToReplacedWorkspace(key: string, vault: string, workspace: string): boolean {
  const [draftVault, draftWorkspace] = JSON.parse(key) as [string, string | null];
  return draftVault === vault && draftWorkspace !== workspace;
}

export function handoffRoles(status: HostStatus): AgentRole[] {
  return status.agents_dir ? (status.agent_roles ?? []) : [];
}

export function roleEnvironment(root: string, role: string): string {
  if (root.startsWith("/")) return `${root.replace(/\/+$/, "")}/${role}`;
  return `${root.replace(/[/\\]+$/, "")}\\${role}`;
}

export function roleLabel(role: AgentRole | null): string {
  if (!role) return ASSISTANT;
  return role.name === ASSISTANT ? `${role.name} (role)` : role.name;
}

export function taskExcerpt(task: TaskSource): TaskExcerpt {
  const { description } = splitBody(task.body);
  const limit = 1200;
  const points = Array.from(description.slice(0, (limit + 1) * 2));
  const excerpt = points.length > limit ? `${points.slice(0, limit).join("").trimEnd()}…` : description;
  return { id: task.id, title: task.title, excerpt };
}

export function handoffText(status: HostStatus, role: AgentRole | null, draft: HandoffDraft): string {
  const header = [`Mode: ${draft.mode}`, `Recipient: ${roleLabel(role)}`, `Workspace: ${status.vault}`];
  if (role && status.agents_dir) header.push(`Agent environment: ${roleEnvironment(status.agents_dir, role.name)}`);
  return [header.join("\n"), nativePrompt(role, draft)].join("\n\n");
}

export function nativePrompt(role: AgentRole | null, draft: HandoffDraft): string {
  const sections = [`${MODE_PROMPTS[draft.mode]} Do not claim or edit tasks.`];
  const skills = role?.skills.filter((skill) => draft.skills.includes(skill)) ?? [];
  if (skills.length) {
    sections.push(["Selected skill references (relative to the agent environment):", ...skills.map((skill) => `- ${skill}`)].join("\n"));
  }
  if (draft.task) {
    const { id, title, excerpt } = draft.task;
    sections.push([`Task context (${id}): ${title}`, excerpt].filter(Boolean).join("\n"));
  }
  sections.push(`Message:\n${draft.message}`);
  return sections.join("\n\n");
}
