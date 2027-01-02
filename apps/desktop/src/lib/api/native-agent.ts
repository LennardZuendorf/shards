import { invoke } from "@tauri-apps/api/core";
import { CallError, runtime, uiCapabilities } from "@/lib/transport";

type Recipient = { vault: string; role: string | null };
export type AgentChange =
  | { op: "link" }
  | { op: "stop"; linkId: string }
  | { op: "ask"; linkId: string; requestId: string; turn: number; prompt: string };

type Operation = AgentChange | { op: "inspect" } | { op: "poll"; linkId: string };

export type AgentSnapshot = {
  linkId: string | null;
  adapter: string | null;
  state: "unlinked" | "linked" | "running" | "ready" | "stopped" | "failed";
  turn: number;
  text: string;
  reason: string | null;
  error: string | null;
  requestId: string | null;
};

export async function supportsNativeAgent(): Promise<boolean> {
  return runtime() === "tauri" && (await uiCapabilities()).has("native.agent.v1");
}

export async function nativeAgent(recipient: Recipient, operation: Operation) {
  if (runtime() !== "tauri") throw new CallError("unsupported", "Native chat is available in the desktop app.");
  return invoke<AgentSnapshot | { error: string } | null>("shards_agent", { request: { ...recipient, ...operation } });
}
