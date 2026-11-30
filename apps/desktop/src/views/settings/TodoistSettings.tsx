/**
 * Settings > Todoist: sync state, the write-only token field, Sync now, and the config that is
 * read-only here (change it with `shards config set`). The token goes to `host_todoist_token_set`
 * and nowhere else: the field is masked, cleared after every save, and no message, title or
 * error ever contains it. Sync now doubles as the connection test, because a sync is the only
 * honest check that the token and Todoist both work.
 */
import { RefreshCwIcon } from "lucide-react";
import { useState, type FormEvent } from "react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Skeleton } from "@/components/ui/skeleton";
import { useTodoistActions, useTodoistSyncing } from "@/components/todoist/hooks";
import { useTodoistStatus } from "@/lib/hooks";
import { timestampLabel } from "@/lib/dates";
import { useNow } from "@/lib/now";
import {
  agoLabel,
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

const Code = ({ children }: { children: string }) => <code className="rounded bg-muted px-1 py-0.5 font-mono text-xs">{children}</code>;
const Hint = ({ children }: { children: React.ReactNode }) => <p className="mt-1 text-xs text-muted-foreground">{children}</p>;

type Inline = { tone: "status" | "alert"; text: string } | null;

export function TodoistSettings() {
  const { data } = useTodoistStatus();
  const syncing = useTodoistSyncing();
  const { sync, saveToken, removeToken, savingToken, removingToken } = useTodoistActions();
  const now = useNow();
  const [token, setToken] = useState("");
  const [tokenMsg, setTokenMsg] = useState<Inline>(null);
  const [syncMsg, setSyncMsg] = useState<Inline>(null);

  const display = todoistDisplay(data, syncing);
  if (display === "unsupported") return null;
  const desc = "Two-way sync with your Todoist account. Background sync runs while shards watch is running; this window only starts one-off syncs.";

  if (display === "loading") {
    return (
      <Section id="todoist" title="Todoist" icon={RefreshCwIcon} description={desc}>
        <div className="space-y-2 p-4">
          <Skeleton className="h-4 w-2/3" />
          <Skeleton className="h-4 w-1/2" />
        </div>
      </Section>
    );
  }
  if (!data?.ok) {
    return (
      <Section id="todoist" title="Todoist" icon={RefreshCwIcon} description={desc}>
        <Row label="Status">
          <StatusText display={display} status={null} now={now} />
          <Hint>{data && !data.ok ? data.error : ""} The status is read again every 10 seconds.</Hint>
        </Row>
      </Section>
    );
  }

  const s: TodoistStatus = data.status;
  const configured = s.config.configured;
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
    const r = await saveToken(value);
    setTokenMsg(r.ok ? null : { tone: "alert", text: r.message });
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
    <Section id="todoist" title="Todoist" icon={RefreshCwIcon} description={desc}>
      <Row label="Status">
        <StatusText display={display} status={s} now={now} />
        {display === "not_configured" && (
          <Hint>
            Add a <Code>[todoist]</Code> section to the config, for example with <Code>shards config set todoist.interval_secs 300</Code>.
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
        {s.last_ok ? (
          <>
            {agoLabel(s.last_ok, now)}
            {s.last_report ? ` · ${reportLabel(s.last_report)}` : ""}
          </>
        ) : (
          "Never"
        )}
      </Row>
      <Row label="Next sync">
        {s.next_due ? timestampLabel(new Date(s.next_due)) : <span className="text-muted-foreground">Not scheduled. Start <Code>shards watch</Code> for background sync.</span>}
      </Row>

      <Row label="Token">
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
      </Row>

      <Row label="Sync now">
        <div className="flex flex-wrap items-center gap-2">
          <Button type="button" variant="outline" size="sm" disabled={!configured || busy} aria-busy={busy || undefined} onClick={onSync}>
            <RefreshCwIcon className={cn(busy && "motion-safe:animate-spin")} />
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

      <Row label="Background sync">
        {intervalLabel(s.config.interval_secs, s.config.background)}
        <Hint>
          Change with <Code>shards config set todoist.interval_secs 300</Code> (0 turns it off) or <Code>shards config set todoist.background true</Code>.
        </Hint>
      </Row>
      <Row label="Two-way projects">
        {s.config.allow_list.length ? (
          <ul className="flex flex-wrap gap-1.5">
            {s.config.allow_list.map((p) => (
              <li key={p} className="rounded-md bg-secondary px-1.5 py-0.5 text-xs font-medium">
                {p}
              </li>
            ))}
          </ul>
        ) : (
          "None: every project is pulled, nothing is pushed."
        )}
        <Hint>
          Change with <Code>shards config set todoist.projects Work,Home</Code>. Other projects are pulled and read-only.
        </Hint>
      </Row>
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
