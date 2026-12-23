/** Text pasted into a local agent session. IDs are quoted to preserve exact identity. */
const queueQuery = 'shards_task_list with {"mine":true,"status":"open,claimed","limit":-1}';
const readyQuery = 'shards_task_list with {"mine":true,"status":"open","ready":true,"limit":-1}';
const bindingCheck = "Compare the actual identity and vault from Shards MCP server instructions or actual connection context with the expected identity and vault. Stop on a mismatch. If either cannot be established from the connection or results, say so and pause before any write.";
const claimCheck = "Use shards_task_claim with strict:true. Include harness and actual session ID together only if both are available. Before starting, confirm the returned status is claimed and both the owner and claimant are the expected identity. Confirm the returned session matches the actual session when available. Stop and report if any of these checks fail. Report the claim result and the actual session ID used, or say it is unavailable.";

export function taskHandoff(agent: string, task: string, vault?: string): string {
  return `Use Shards in this project as ${JSON.stringify(agent)}${vault ? ` in vault ${JSON.stringify(vault)}` : ""}. ${bindingCheck} Query ${queueQuery}; do not override the actor or owner. Find task ${JSON.stringify(task)} in that queue and confirm its owner is ${JSON.stringify(agent)}. Query ${readyQuery} and confirm that exact open, unclaimed task is ready. ${claimCheck} If it is blocked, reassigned, already held, or its existing session is unknown, leave it alone and tell me what you found.`;
}

export function queueHandoff(agent: string, vault?: string): string {
  return `Use Shards in this project as ${JSON.stringify(agent)}${vault ? ` in vault ${JSON.stringify(vault)}` : ""}. ${bindingCheck} Query ${queueQuery}; do not override the actor or owner. Show unfinished assignments and active claims. Resume work only if this session already holds it. Otherwise, when I ask you to start, query ${readyQuery} and select an open, unclaimed assignment owned by ${JSON.stringify(agent)}. ${claimCheck} Never take over another claim or one with an unknown session. Tell me if the queue is empty or what is blocking pickup.`;
}

export function verificationPrompt(agent: string, task: string, vault: string): string {
  return `Use ${queueQuery} and no actor or owner override to list unfinished assignments and active claims. Compare the actual identity and vault from Shards MCP server instructions or actual connection context with expected identity ${JSON.stringify(agent)} and vault ${JSON.stringify(vault)}. Stop on a mismatch, even if the task ID matches. Find task ${JSON.stringify(task)} in that queue. Report the exact task ID and owner you found, and the actual identity and vault. Say when either is unavailable; do not echo the expected values as observed facts. Do not claim or change the task. If MCP is unavailable, the vault or identity differs, or the queue is empty, tell me what you found.`;
}

export function shellQuote(value: string): string {
  return `'${value.replaceAll("'", "'\\''")}'`;
}

/** A unique test-task title. Letters only: Quick Add reads digit runs such as `460d` as dates. */
export function testTaskTitle(): string {
  const id = Array.from(crypto.getRandomValues(new Uint8Array(12)), (byte) => "bcdfghjklmnpqrst"[byte & 15]).join("");
  return `Shards setup verification ${id}`;
}
