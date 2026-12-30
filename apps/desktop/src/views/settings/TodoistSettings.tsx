/**
 * Settings > Todoist: sync state, the write-only token field, Sync now, and the settings the
 * connect wrote. The token goes to `host_todoist_connect` and nowhere else: the field is masked,
 * cleared after every save, and no message, title or error ever contains it. Saving the first
 * token is the whole setup: the host stores it, creates the `[todoist]` defaults and runs one
 * sync, and this screen then shows what is in effect.
 */
import { ShardsGlyph } from "@/components/shared/ShardsIcon";
import { useState, type FormEvent } from "react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Skeleton } from "@/components/ui/skeleton";
import { useTodoistActions, useTodoistSyncing } from "@/components/todoist/hooks";
import { todoistCredentialAction, todoistCredentialLabel, type HubTodoistCredential } from "@/lib/api/hub";
import { useTodoistStatus } from "@/lib/hooks";
import { isMac } from "@/lib/hotkeys";
import { timestampLabel } from "@/lib/dates";
import { useNow } from "@/lib/now";
import {
  agoLabel,
  connectOutcomeMessage,
  intervalLabel,
  reportLabel,
  syncOutcomeMessage,
  todoistDisplay,
  todoistLabel,
  tokenSourceLabel,
  type TodoistDisplay,
} from "@/lib/todoist";
import type { TodoistStatus } from "@/lib/types";
import { cn } from "@/lib/utils";
import { Row, Section } from "./parts";

const DOT: Record<TodoistDisplay, string> = {
  idle: "bg-success",
  running: "bg-status-working motion-safe:animate-pulse-dot",
  error: "bg-destructive",
  no_token: "bg-warning",
  off: "bg-muted-foreground/50",
  unreachable: "bg-muted-foreground/50",
  loading: "bg-muted-foreground/50",
  unsupported: "bg-muted-foreground/50",
  not_configured: "bg-muted-foreground/50",
};

const LINKED_DESC = "Two-way sync with your Todoist account, managed on the remote server.";

const Hint = ({ children }: { children: React.ReactNode }) => <p className="mt-1 text-xs text-muted-foreground">{children}</p>;

type Inline = { tone: "status" | "alert"; text: string } | null;

export function TodoistSettings({ onRemoteToken, onRemoteServer, remoteCredential }: {
  onRemoteToken?: () => void;
  onRemoteServer?: () => void;
  remoteCredential?: HubTodoistCredential;
} = {}) {
  const { data } = useTodoistStatus();
  const syncing = useTodoistSyncing();
  const { sync, connect, removeToken, savingToken, removingToken } = useTodoistActions();
  const now = useNow();
  const [token, setToken] = useState("");
  const [tokenMsg, setTokenMsg] = useState<Inline>(null);
  const [syncMsg, setSyncMsg] = useState<Inline>(null);

  const display = todoistDisplay(data, syncing);
  if (display === "unsupported") return null;
  const desc = "Two-way sync with your Todoist account. Saving a token sets the integration up, runs the first sync, and turns on background sync: while Shards is open, it runs again at the interval below.";

  if (display === "loading") {
    return (
      <Section id="todoist" title="Todoist" icon={ShardsGlyph.sync} description={desc}>
        <div className="space-y-2 p-4">
          <Skeleton className="h-4 w-2/3" />
          <Skeleton className="h-4 w-1/2" />
        </div>
      </Section>
    );
  }
  if (!data?.ok) {
    return (
      <Section id="todoist" title="Todoist" icon={ShardsGlyph.sync} description={desc}>
        <Row label="Status">
          <StatusText display={display} status={null} now={now} />
          <Hint>{data && !data.ok ? data.error : ""} The status is read again every 10 seconds.</Hint>
        </Row>
      </Section>
    );
  }

  const s: TodoistStatus = data.status;
  // A linked vault has no token field and no local schedule: the hub owns both.
  const linked = s.source === "hub";
  const hubSyncs = linked && s.hub_reported === true;
  const lastRun = linked && !hubSyncs ? null : s.last_ok;
  const canSync = s.config.configured || hubSyncs;
  const tokenFromStore = s.token.source === "keychain" || s.token.source === "file";
  // A sync from another process (watch, CLI) counts too: the host answers `busy` to a second one.
  const busy = display === "running";
  const canRemove = s.token.present && tokenFromStore;

  const onSave = async (e: FormEvent) => {
    e.preventDefault();
    const value = token.trim();
    if (!value) return;
    // The field is emptied before the request goes out, so the value lives only in `value` and the call.
    setToken("");
    const r = await connect(value);
    if (!r.ok) setTokenMsg({ tone: "alert", text: r.message });
    else {
      const m = connectOutcomeMessage(r.value);
      setTokenMsg({ tone: m.tone === "error" ? "alert" : "status", text: m.text });
    }
  };
  const onRemove = async () => {
    const r = await removeToken();
    setTokenMsg(r.ok ? null : { tone: "alert", text: r.message });
  };
  const onSync = async () => {
    setSyncMsg(null);
    const r = await sync();
    if (!r.ok) setSyncMsg({ tone: "alert", text: r.message });
    else setSyncMsg({ tone: "status", text: syncOutcomeMessage(r.value).text });
  };

  return (
    <Section id="todoist" title="Todoist" icon={ShardsGlyph.sync} description={linked ? LINKED_DESC : desc}>
      <Row label="Status">
        <StatusText display={display} status={s} now={now} />
        <Hint>{linked ? "Runs on the remote server."
          : !s.config.background || s.config.interval_secs === 0 ? "Background sync is off on this device."
            : isMac ? "Runs on this Mac." : "Runs on this device."}</Hint>
        {!linked && display === "not_configured" && (
          <Hint>
            Not set up yet. Save a token here: Shards creates the [todoist] section, turns on background sync and runs the first sync. It repeats while Shards is open.
          </Hint>
        )}
        {display === "error" && s.last_error && (
          <Hint>
            {s.last_error}
            {s.consecutive_failures > 1 ? ` (${s.consecutive_failures} failures in a row)` : ""}
          </Hint>
        )}
      </Row>
      <Row label="Last sync">
        {lastRun ? (
          <>
            {agoLabel(lastRun, now)}
            {s.last_report ? ` · ${reportLabel(s.last_report)}` : ""}
          </>
        ) : (
          "Never"
        )}
      </Row>
      <Row label="Next sync">
        {s.next_due && (!linked || hubSyncs) ? (
          timestampLabel(new Date(s.next_due))
        ) : linked ? (
          <span className="text-muted-foreground">Waiting for the remote server to report its schedule.</span>
        ) : s.config.background && s.config.interval_secs > 0 ? (
          "Waiting for the next background run."
        ) : (
          <span className="text-muted-foreground">Not scheduled.</span>
        )}
      </Row>

      <Row label="Token">
        {linked ? (
          <div className="space-y-2">
            <p>{display === "no_token" ? remoteCredential?.present
              ? "Todoist sync paused · waiting for the server’s next run."
              : "Todoist sync paused · the remote server needs a token."
              : display === "off" ? "Todoist sync is switched off on the remote server."
                : "The remote server manages the Todoist token."}</p>
            {remoteCredential && <Hint>{todoistCredentialLabel(remoteCredential)}</Hint>}
            {onRemoteToken && remoteCredential?.writable !== false && (
              <Button type="button" variant="outline" size="sm" onClick={onRemoteToken}>
                {todoistCredentialAction(remoteCredential, display === "no_token")}
              </Button>
            )}
          </div>
        ) : (
          <form onSubmit={onSave} autoComplete="off">
            <p>{tokenSourceLabel(s.token.source)}</p>
            <div className="mt-2 flex flex-wrap items-center gap-2">
              <Input
                type="password"
                name="todoist-api-token"
                aria-label="Todoist API token"
                autoComplete="off"
                spellCheck={false}
                autoCapitalize="off"
                placeholder={s.token.present ? "Paste a new token" : "Paste your API token"}
                value={token}
                onChange={(e) => setToken(e.target.value)}
                className="max-w-72 min-w-40 flex-1"
              />
              <Button type="submit" size="sm" disabled={!token.trim() || savingToken}>
                Save token
              </Button>
              <Button type="button" variant="outline" size="sm" disabled={!canRemove || removingToken} onClick={onRemove}>
                Remove token
              </Button>
            </div>
            <Hint>
              Write-only: Shards stores it in the macOS keychain (a 0600 file elsewhere) and never shows it again.
              {s.token.present && !tokenFromStore && " It comes from outside Shards. Unset it where it is defined; Remove cannot reach it."}
            </Hint>
            {tokenMsg && (
              <p role={tokenMsg.tone} className={cn("mt-1 text-xs", tokenMsg.tone === "alert" ? "text-destructive" : "text-muted-foreground")}>
                {tokenMsg.text}
              </p>
            )}
          </form>
        )}
      </Row>

      <Row label="Sync now">
        <div className="flex flex-wrap items-center gap-2">
          <Button type="button" variant="outline" size="sm" disabled={!canSync || busy} aria-busy={busy || undefined} onClick={onSync}>
            <ShardsGlyph.sync className={cn(busy && "motion-safe:animate-spin")} />
            Sync now
          </Button>
          {syncMsg && (
            <span role={syncMsg.tone} className={cn("text-[13px]", syncMsg.tone === "alert" && "text-destructive")}>
              {syncMsg.text}
            </span>
          )}
        </div>
        <Hint>Also tests the connection: a wrong token or an unreachable Todoist shows up here.</Hint>
      </Row>

      {linked ? (
        <Row label="Background sync and projects">
          Managed on the remote server.
          {onRemoteServer && (
            <Button type="button" className="mt-2 block" variant="outline" size="sm"
              onClick={onRemoteServer}>View remote server</Button>
          )}
        </Row>
      ) : (
        <>
          <Row label="Background sync">
            {intervalLabel(s.config.interval_secs, s.config.background)}
            <Hint>
              Stored in [todoist] as interval_secs and background. Saving a token sets them; while Shards is open, syncs repeat at this interval. This screen shows the values in effect.
            </Hint>
          </Row>
          <Row label="Two-way projects">
            {s.config.allow_list.length ? (
              <ul className="flex flex-wrap gap-1.5">
                {s.config.allow_list.map((p) => (
                  <li key={p} className="rounded-full bg-secondary px-1.5 py-0.5 text-xs font-medium">
                    {p}
                  </li>
                ))}
              </ul>
            ) : (
              "None: every project is pulled, nothing is pushed."
            )}
            <Hint>
              Every project is pulled into tasks. Only these are pushed back to Todoist; the rest stay read-only here.
            </Hint>
          </Row>
          {onRemoteServer && (
            <Row label="Remote server">
              <Button type="button" variant="outline" size="sm"
                onClick={onRemoteServer}>Set up remote server</Button>
            </Row>
          )}
        </>
      )}
    </Section>
  );
}

function StatusText({ display, status, now }: { display: TodoistDisplay; status: TodoistStatus | null; now: Date }) {
  return (
    <span className="inline-flex items-center gap-2">
      <span aria-hidden className={cn("size-2 shrink-0 rounded-full", DOT[display])} />
      {todoistLabel(display, status, now)}
    </span>
  );
}
