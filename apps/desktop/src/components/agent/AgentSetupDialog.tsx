import { useEffect, useState } from "react";
import { openQuickAdd } from "@/app/quickadd-store";
import { toast } from "sonner";
import { Dialog, DialogContent, DialogDescription, DialogTitle } from "@/components/ui/dialog";
import { Button } from "@/components/ui/button";
import { useHostStatus, useTasks } from "@/lib/hooks";
import type { Member } from "@/lib/types";
import { shellQuote, testTaskTitle, verificationPrompt } from "./handoff";
import { useUnsaved } from "@/lib/unsaved";

const verificationKey = "shards-agent-setup-verified";
let verificationMemory = "";
function readVerification() {
  try { return sessionStorage.getItem(verificationKey) ?? verificationMemory; } catch { return verificationMemory; }
}
function writeVerification(value: string) {
  verificationMemory = value;
  try { if (value) sessionStorage.setItem(verificationKey, value); else sessionStorage.removeItem(verificationKey); } catch { /* memory fallback */ }
}

/** The saved confirmation's fields: host, vault, config path and agent ID. */
function parseVerification(value: string): (string | undefined)[] {
  try { const parsed: unknown = JSON.parse(value || "[]"); return Array.isArray(parsed) ? parsed : []; } catch { return []; }
}

function copy(text: string) {
  void navigator.clipboard.writeText(text).then(() => toast.success("Copied"), () => toast.error("Couldn’t copy"));
}

export function AgentSetupDialog({ members, initialMember, open, onOpenChange }: { members: Member[]; initialMember?: Member | null; open: boolean; onOpenChange: (open: boolean) => void }) {
  const status = useHostStatus();
  const tasks = useTasks();
  const [selected, setSelected] = useState(initialMember?.id ?? "");
  const [host, setHost] = useState(() => parseVerification(readVerification())[0] ?? "Claude Code");
  const [taskId, setTaskId] = useState("");
  const [binary, setBinary] = useState("");
  const [marketplace, setMarketplace] = useState("");
  const [sessionId, setSessionId] = useState("");
  useUnsaved("agent-setup", open && (binary + marketplace + sessionId).trim() !== "");
  const [confirmed, setConfirmed] = useState(() => ({ context: readVerification() }));
  const [, savedVault, savedConfig, savedAgent] = parseVerification(confirmed.context);
  const selectedId = selected || members.find((m) => m.id === savedAgent)?.id || members[0]?.id || "";
  const member = members.find((m) => m.id === selectedId);
  const candidates = (tasks.data ?? []).filter((t) => t.owner === selectedId && t.status === "open" && !t.claimed_by);
  // Claimed work stays selectable, so pickup can still be checked after the dialog was closed.
  const claimed = (tasks.data ?? []).filter((t) => t.owner === selectedId && t.status === "claimed");
  const selectedTask = (tasks.data ?? []).find((t) => t.id === taskId);
  const task = candidates.find((t) => t.id === taskId);
  const vault = status.data?.vault;
  const config = status.data?.config_path;
  const context = JSON.stringify([host, vault, config, selectedId]);
  // Another vault or config voids the confirmation. A failed status read (null data) says nothing
  // about either, and opening setup for another agent leaves this agent's confirmation alone.
  const bindingChanged = !!status.data && !!confirmed.context && (savedVault !== vault || savedConfig !== config);
  useEffect(() => {
    if (bindingChanged) writeVerification("");
  }, [bindingChanged]);
  const absoluteConfig = config?.startsWith("/") ? config : null;
  const bindingReady = !!absoluteConfig && !!vault?.startsWith("/") && !!member;
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="max-h-[90vh] overflow-y-auto sm:max-w-xl [&>*]:min-w-0">
        <DialogTitle>Set up an agent</DialogTitle>
        <DialogDescription>Connect a local session to this vault and verify its queue.</DialogDescription>
        <label className="grid gap-1">Agent
          <select className="rounded border bg-background p-2" value={selectedId} onChange={(e) => { setSelected(e.target.value); setTaskId(""); setSessionId(""); writeVerification(""); setConfirmed({ context: "" }); }}>
            {!members.length && <option value="">No configured agents</option>}
            {members.map((m) => <option key={m.id} value={m.id}>{m.name} · {m.id}</option>)}
          </select>
        </label>
        {!members.length && <p>Add an agent to the allowed identities and <code>[[members]]</code> in the Shards config, then reload the app. It can receive assignments before its first activity.</p>}
        <p>Vault: <code className="break-all">{vault ?? "Unavailable"}</code><br />Identity: <code>{member?.id ?? "Unavailable"}</code></p>
        <label className="grid gap-1">AI app
          <select className="rounded border bg-background p-2" value={host} onChange={(e) => { setHost(e.target.value); setSessionId(""); writeVerification(""); setConfirmed({ context: "" }); }}>
            <option>Claude Code</option><option>Codex</option>
          </select>
        </label>
        <p>To connect Claude Code or Codex, run <code>shards install</code> in a terminal. Connecting does not start an agent: ask it to take a task, or schedule it as <code>docs/agent-tasks.md</code> in the Shards repository shows.</p>
        <p>The steps below build the guarded developer preview instead, which is not published. For a local candidate, build a package bound to this config and identity using <code>--config</code>, <code>--vault</code> and <code>--agent</code>. One local binding can be installed per host profile at a time. Keep the generated marketplace folder in place while using the plugin. To rebind, use a fresh host profile or remove the previous Shards plugin and marketplace before replacing it, then verify again.</p>
        {bindingReady ? <p>From a Shards source checkout, run <code>cargo build --locked -p shards -p shards-host --bin shards-harness --bin shards-daemon</code>. Enter the absolute path to the resulting target/debug/shards-harness below. Keep shards-daemon beside it. Node 24.15 or newer is required to build the candidate. The output must be a new directory.</p> : <p>Absolute config and vault paths are required to bind this vault. Configure them and retry.</p>}
        <label className="grid gap-1">Native shards-harness absolute path<input className="rounded border bg-background p-2" value={binary} onChange={(e) => setBinary(e.target.value)} placeholder="/absolute/path/shards-harness" /></label>
        <label className="grid gap-1">Local marketplace absolute path
          <input className="rounded border bg-background p-2" value={marketplace} onChange={(e) => setMarketplace(e.target.value)} placeholder="/absolute/path" />
        </label>
        {bindingReady && absoluteConfig && vault && member && binary.startsWith("/") && marketplace.startsWith("/") && <div className="space-y-2"><p>Run from the source checkout:</p><pre className="overflow-x-auto rounded bg-muted p-2 text-xs">{`node scripts/package-agent-plugin.ts --host ${host === "Claude Code" ? "claude" : "codex"} --output ${shellQuote(marketplace)} --binary ${shellQuote(binary)} --marketplace --config ${shellQuote(absoluteConfig)} --vault ${shellQuote(vault)} --agent ${shellQuote(member.id)}`}</pre><Button size="sm" variant="outline" onClick={() => copy(`node scripts/package-agent-plugin.ts --host ${host === "Claude Code" ? "claude" : "codex"} --output ${shellQuote(marketplace)} --binary ${shellQuote(binary)} --marketplace --config ${shellQuote(absoluteConfig)} --vault ${shellQuote(vault)} --agent ${shellQuote(member.id)}`)}>Copy build command</Button></div>}
        {bindingReady && marketplace.startsWith("/") && <div className="space-y-2"><p>Run this in a terminal:</p><pre className="overflow-x-auto rounded bg-muted p-2 text-xs">{host === "Claude Code" ? `claude plugin install shards --marketplace ${shellQuote(marketplace)} --scope user` : `codex plugin marketplace add ${shellQuote(marketplace)}`}</pre><Button size="sm" variant="outline" onClick={() => copy(host === "Claude Code" ? `claude plugin install shards --marketplace ${shellQuote(marketplace)} --scope user` : `codex plugin marketplace add ${shellQuote(marketplace)}`)}>Copy install command</Button>{host === "Codex" && <p>Open Plugins in Codex, choose the marketplace, and install Shards.</p>}</div>}
        <p>Developer candidate checks: macOS Apple Silicon with Claude Code 2.1.347, and Codex bundled engine 0.177.4. The Codex app GUI installation remains unverified.</p>
        <p>Start a fresh local session or reload the plugin after installation. Basic MCP and skills pickup does not require enrollment. Guarded setup is unavailable until hook trust and enrollment are validated.</p>
        <div className="space-y-2 border-t pt-3"><h3 className="font-semibold">Verify setup</h3><p>Choose an open, unclaimed assignment. Ask the receiving session to query its own queue and compare its answer with the ID and owner below. A direct task lookup is insufficient.</p>
          <label className="grid gap-1">Assignment
            <select className="rounded border bg-background p-2" value={selectedTask?.id ?? ""} onChange={(e) => { setTaskId(e.target.value); setSessionId(""); }}><option value="">Choose a task</option>{selectedTask && !task && !claimed.includes(selectedTask) && <option value={selectedTask.id}>{selectedTask.title} · {selectedTask.id}</option>}{candidates.map((t) => <option key={t.id} value={t.id}>{t.title} · {t.id}</option>)}{claimed.map((t) => <option key={t.id} value={t.id}>{t.title} · {t.id} (claimed)</option>)}</select>
          </label>
          {selectedTask && !task && <p role="status">{selectedTask.owner !== selectedId ? "This task was reassigned." : selectedTask.status === "claimed" ? `Claimed by ${selectedTask.claimed_by ?? "unknown"}.` : "This task is no longer an open, unclaimed assignment."}</p>}
          {selectedTask?.status === "claimed" && selectedTask.owner === selectedId && <div><p>Recorded claim: {selectedTask.claimed_by ?? "unknown"}{selectedTask.claim_harness ? ` · ${selectedTask.claim_harness}` : ""}{selectedTask.claim_session ? ` · session ${selectedTask.claim_session}` : " · session unavailable"}.</p><label className="grid gap-1">Session ID reported by the host<input className="w-full rounded border bg-background p-2" value={sessionId} onChange={(e) => setSessionId(e.target.value)} /></label><p>{sessionId && selectedTask.claimed_by === selectedId && selectedTask.claim_harness === (host === "Claude Code" ? "claude-code" : "codex") && selectedTask.claim_session === sessionId ? "Session pickup verified against the recorded claim." : "Session pickup unverified."}</p></div>}
          {!candidates.length && <p>No open, unclaimed assignments.</p>}
          {member && <Button size="sm" variant="outline" onClick={() => { onOpenChange(false); openQuickAdd({ owner: member.id, text: testTaskTitle() }); }}>Create test task</Button>}
          {task && member && vault && <><p>Expected: <code>{task.id}</code> owned by <code>{member.id}</code> in <code className="break-all">{vault}</code>.</p><Button size="sm" variant="outline" onClick={() => copy(verificationPrompt(member.id, task.id, vault))}>Copy verification prompt</Button><div><Button size="sm" variant="outline" disabled={!bindingReady} onClick={() => { writeVerification(context); setConfirmed({ context }); }}>I compared the queue result</Button></div></>}
          {confirmed.context === context && readVerification() === context && <p role="status">Setup verified for {host}, {member?.id}, and this vault by your confirmation.</p>}
        </div>
      </DialogContent>
    </Dialog>
  );
}
