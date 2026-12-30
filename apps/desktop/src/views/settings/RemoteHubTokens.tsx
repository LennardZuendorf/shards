import { useState, type FormEvent } from "react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import {
  hostHubTokenCreate, hostHubTokenList, hostHubTokenRevoke,
  type HubTarget, type HubToken, type IssuedHubToken,
} from "@/lib/api/hub";
import { timestampLabel } from "@/lib/dates";
import { useNow } from "@/lib/now";
import { AdminSecret, HubDialog, HubDialogActions, HubFeedback, HubField, HubPanel } from "./hub-parts";
import { credentialError, selectClass, takeSecret, uncertainOutcome, useHubOperation, useHubReview } from "./hub-operations";
import { Row } from "./parts";

type TokenAction = { kind: "list" | "create" } | { kind: "revoke"; token: HubToken };

const shortId = (id: string) => id.slice(0, 8);

function tokenDescription(token: HubToken, now: Date) {
  const expiry = token.expires ? new Date(token.expires) : null;
  return [
    token.scopes.includes("tasks:write") ? "Read and write tasks" : "Read-only tasks",
    token.created && `Created ${timestampLabel(new Date(token.created))}`,
    expiry ? `${expiry <= now ? "Expired" : "Expires"} ${timestampLabel(expiry)}` : "No expiry",
    token.revoked && "Revoked",
  ].filter(Boolean).join(" · ");
}

export function RemoteHubTokens({ target, mutationsLocked = false }: { target: HubTarget; mutationsLocked?: boolean }) {
  const [tokens, setTokens] = useState<HubToken[]>();
  const [action, setAction] = useState<TokenAction>();
  const [issued, setIssued] = useState<IssuedHubToken>();
  const [error, setError] = useState("");
  const { busy, run } = useHubOperation();
  const gate = useHubReview(target.vault, target.url, "tokens");
  const needsReview = !!gate.review;
  const endpoint = `${target.url}/mcp`;
  const now = useNow();

  const open = (next: TokenAction) => {
    setError("");
    setAction(next);
  };
  const submit = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (!action || busy) return;
    const marker = gate.current();
    if (marker?.pending || ((marker || mutationsLocked) && action.kind !== "list")) return;
    const form = event.currentTarget;
    const fields = new FormData(form);
    const admin_secret = takeSecret(form, "admin_secret");
    if (!admin_secret) return;
    const admin = { ...target, admin_secret };
    setError("");

    const recover = (error: unknown) => {
      if (uncertainOutcome(error)) {
        setAction(undefined);
        setError("The token change may have reached the server. Review the token list before retrying.");
      } else {
        setError(credentialError(error, "The server could not complete this token request."));
      }
    };
    if (action.kind === "list") {
      void run(() => hostHubTokenList(admin), (list) => {
        setTokens(list);
        gate.resolve(marker);
        setAction(undefined);
      }, (error) => setError(credentialError(error, "Could not read the agent token list.")));
    } else if (action.kind === "create") {
      const agent = String(fields.get("agent") ?? "").trim();
      if (!agent) {
        setError("Enter an agent name.");
        return;
      }
      void run(() => gate.track(() => hostHubTokenCreate({
        ...admin, agent, read_only: fields.get("access") === "read", days: Number(fields.get("days")),
      })), (reply) => {
        setAction(undefined);
        setIssued(reply);
        const { metadata } = reply;
        if (metadata) {
          setTokens((rows) => rows && [...rows, metadata]);
          gate.resolve(gate.current());
        }
      }, recover);
    } else if (action.kind === "revoke") {
      const { id } = action.token;
      void run(() => gate.track(() => hostHubTokenRevoke({ ...admin, id })), () => {
        setTokens((rows) => rows?.map((row) => row.id === id ? { ...row, revoked: Date.now() } : row));
        gate.resolve(gate.current());
        setAction(undefined);
        toast.success("Agent token revoked.");
      }, recover);
    }
  };

  return (
    <HubPanel title="Agent tokens" description="Give Codex or Claude Code access to this vault’s tasks." action={
      <Button size="sm" disabled={busy || needsReview || mutationsLocked} onClick={() => open({ kind: "create" })}>Create token</Button>
    }>
      <Row label="MCP endpoint" mono copyValue={endpoint}>{endpoint}</Row>
      <Row label="Manage tokens">
        <div className="flex flex-wrap items-center gap-2">
          <Button size="sm" variant="outline" disabled={busy || gate.review?.pending} onClick={() => open({ kind: "list" })}>
            {tokens ? "Refresh token list" : "View tokens"}
          </Button>
          {!tokens && <span className="text-xs text-muted-foreground">Requires the server admin secret.</span>}
        </div>
        {!action && <HubFeedback error={!!error || (needsReview && !gate.review?.pending)}>
          {error || (gate.review?.pending ? "A token change is in progress." : needsReview && "Review the token list before making another change.")}
        </HubFeedback>}
      </Row>
      {tokens?.length === 0 && <p className="px-4 py-3 text-xs text-muted-foreground">No agent tokens.</p>}
      {tokens?.map((token) => (
        <div key={token.id} className="flex flex-wrap items-center justify-between gap-2 border-b px-4 py-3 last:border-b-0">
          <div className="min-w-0">
            <p className="break-all text-sm font-medium">{token.agent}</p>
            <p className="text-xs text-muted-foreground">{tokenDescription(token, now)}</p>
            <p className="text-xs text-muted-foreground">Token ID <code title={token.id}>{shortId(token.id)}</code></p>
          </div>
          {!token.revoked && (
            <Button size="sm" variant="outline" disabled={busy || needsReview || mutationsLocked} aria-label={`Revoke token for ${token.agent} (${shortId(token.id)})`}
              onClick={() => open({ kind: "revoke", token })}>Revoke</Button>
          )}
        </div>
      ))}
      {action && (
        <HubDialog
          title={action.kind === "create" ? "Create agent token" : action.kind === "revoke" ? "Revoke agent token?" : "View agent tokens"}
          description={action.kind === "create" ? "Grant a client access to the tasks on this server." :
            action.kind === "revoke" ? `Clients using token ${shortId(action.token.id)} for ${action.token.agent} will lose access.` : "Enter the admin secret to list this server’s agent tokens."}
          busy={busy} onClose={() => setAction(undefined)}
        >
          <form onSubmit={submit} autoComplete="off">
            <div className="space-y-3">
              {action.kind === "create" && (
                <>
                  <HubField label="Agent name"><Input name="agent" maxLength={64} required placeholder="codex-desktop" /></HubField>
                  <div className="grid gap-3 sm:grid-cols-2">
                    <HubField label="Access">
                      <select name="access" className={selectClass} defaultValue="read">
                        <option value="read">Read-only</option>
                        <option value="write">Read and write</option>
                      </select>
                    </HubField>
                    <HubField label="Expiry">
                      <select name="days" className={selectClass} defaultValue="90">
                        {[7, 30, 90, 365].map((days) => <option key={days} value={days}>{days} days</option>)}
                      </select>
                    </HubField>
                  </div>
                </>
              )}
              <AdminSecret />
              <HubFeedback error>{error}</HubFeedback>
            </div>
            <HubDialogActions onCancel={() => setAction(undefined)} disabled={busy}>
              <Button type="submit" disabled={busy || gate.review?.pending || ((mutationsLocked || needsReview) && action.kind !== "list")} variant={action.kind === "revoke" ? "destructive" : "default"}>
                {busy ? "Working…" : action.kind === "create" ? "Create token" : action.kind === "revoke" ? "Revoke token" : "View tokens"}
              </Button>
            </HubDialogActions>
          </form>
        </HubDialog>
      )}
      {issued && (
        <IssuedTokenDialog endpoint={endpoint} issued={issued} onClose={() => setIssued(undefined)} />
      )}
    </HubPanel>
  );
}

function IssuedTokenDialog({ endpoint, issued, onClose }: { endpoint: string; issued: IssuedHubToken; onClose: () => void }) {
  const [client, setClient] = useState("codex");
  const [clipboardError, setClipboardError] = useState("");
  const copy = async (value: string, label: string) => {
    setClipboardError("");
    try {
      await navigator.clipboard.writeText(value);
      toast.success(`${label} copied.`);
    } catch {
      setClipboardError("Could not copy. Select the value and copy it manually.");
    }
  };
  return (
    <HubDialog title="Connect your MCP client" description="Copy the agent token now. Shards shows it once." onClose={onClose}>
      <div className="space-y-3">
        {[[ "Agent token", issued.token ], [ "Server URL", endpoint ]].map(([label, value]) => (
          <div key={label} className="rounded-md border p-3">
            <div className="mb-1 flex items-center justify-between gap-2">
              <span className="text-xs text-muted-foreground">{label}</span>
              <Button size="sm" variant="outline" onClick={() => void copy(value, label)}>Copy {label === "Agent token" ? "token" : "URL"}</Button>
            </div>
            <code className="block break-all select-all text-xs">{value}</code>
          </div>
        ))}
        <HubFeedback error>{clipboardError}</HubFeedback>
        {!issued.metadata && <HubFeedback>Refresh the token list to confirm this token’s details.</HubFeedback>}
        {issued.warning && <HubFeedback>Token created. Review the vault’s agent roster before using it to claim tasks.</HubFeedback>}
        {issued.rebind_required && <HubFeedback>Restart the Shards daemon to apply the updated local task roster.</HubFeedback>}
        <HubField label="MCP client">
          <select className={selectClass} value={client} onChange={(event) => setClient(event.target.value)}>
            <option value="codex">Codex desktop</option>
            <option value="claude">Claude Code</option>
          </select>
        </HubField>
        {client === "codex" ? (
          <p className="rounded-md bg-muted p-3 text-xs">In Settings → MCP servers, add a Streamable HTTP server. Use the URL above. Set the Authorization header to <code>Bearer &lt;agent token&gt;</code>.</p>
        ) : (
          <div className="space-y-2 rounded-md bg-muted p-3 text-xs">
            <p>Add this to the project’s <code>.mcp.json</code> and set <code>SHARDS_TOKEN</code> in the client’s environment.</p>
            <pre className="overflow-auto">{JSON.stringify({ mcpServers: { shards: {
              type: "http", url: endpoint, headers: { Authorization: "Bearer ${SHARDS_TOKEN}" },
            } } }, null, 2)}</pre>
          </div>
        )}
        <div className="flex justify-end"><Button onClick={onClose}>Done</Button></div>
      </div>
    </HubDialog>
  );
}
