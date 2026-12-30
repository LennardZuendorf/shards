import { useQuery, useQueryClient } from "@tanstack/react-query";
import { ServerIcon } from "lucide-react";
import { useState, type FormEvent } from "react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Skeleton } from "@/components/ui/skeleton";
import {
  hostHubCheck, hostHubLink, hostHubStatus, hostHubSyncNow, hostHubUnlink, hubToolUnavailable,
  todoistCredentialAction, todoistCredentialLabel,
  type HubCheck, type HubStatus, type HubTodoistCredential,
} from "@/lib/api/hub";
import { timestampLabel } from "@/lib/dates";
import { isMac } from "@/lib/hotkeys";
import { qk } from "@/lib/query";
import { hubTodoistCredentialMissing } from "@/lib/todoist";
import { CallError } from "@/lib/transport";
import type { TodoistStatus } from "@/lib/types";
import { AdminSecret, HubDialog, HubDialogActions, HubFeedback, HubField, HubPanel } from "./hub-parts";
import { credentialError, goToSettingsSection, takeSecret, uncertainOutcome, useHubOperation, useHubReview } from "./hub-operations";
import { Row } from "./parts";
import { RemoteHubTodoistDialog } from "./RemoteHubTodoist";
import { RemoteHubTokens } from "./RemoteHubTokens";

function vaultName(vault: string) {
  return vault.split(/[\\/]/).filter(Boolean).at(-1) ?? vault;
}

const time = (value: string) => timestampLabel(new Date(value));
const linkOwnerChanged = (error: unknown) => error instanceof CallError && error.kind === "hub_owner_changed";
const linkNeedsReview = (error: unknown) => linkOwnerChanged(error) || uncertainOutcome(error);

export function RemoteHubSettings({ vault, todoist, credentialRequest }: {
  vault: string | null;
  todoist?: TodoistStatus;
  credentialRequest: number;
}) {
  const client = useQueryClient();
  const status = useQuery({
    queryKey: qk.hub.status(vault),
    queryFn: hostHubStatus,
    enabled: !!vault,
    // A background pass can update its status without changing any task files.
    refetchInterval: (query) => query.state.data?.linked ? 30_000 : false,
    refetchOnWindowFocus: "always",
    staleTime: 0,
    retry: false,
  });
  const selected = status.data?.vault === vault ? status.data : undefined;
  const refresh = async () => {
    void client.invalidateQueries({ queryKey: qk.todoist.status });
    const result = await status.refetch();
    return result.isSuccess && result.data.vault === vault;
  };

  return (
    <section id="settings-remote-server" tabIndex={-1} className="scroll-mt-6 space-y-3">
      <div>
        <div className="flex items-center gap-2">
          <ServerIcon className="size-4 text-muted-foreground" />
          <h2 className="text-[15px] font-semibold tracking-tight">Remote server</h2>
        </div>
        <p className="mt-1 text-[13px] text-muted-foreground">Sync this vault’s tasks and connect remote agents.</p>
      </div>
      {status.error && (
        <HubPanel title="Connection" action={<Button variant="outline" size="sm" onClick={refresh}>Refresh status</Button>}>
          <div className="px-4 py-3">
            <HubFeedback error>
              {hubToolUnavailable(status.error) ? "Remote server settings need a newer Shards daemon." : "Could not read the remote server status from the vault daemon."}
            </HubFeedback>
          </div>
        </HubPanel>
      )}
      {selected && (
        <HubVault key={selected.vault}
          status={selected} todoist={todoist} credentialRequest={credentialRequest} refresh={refresh} />
      )}
      {!status.error && !selected && (
        <HubPanel title="Connection">
          <div className="space-y-2 p-4">
            {vault ? <Skeleton className="h-4 w-2/3" /> : <p className="text-xs text-muted-foreground">Select a vault to manage its remote server.</p>}
          </div>
        </HubPanel>
      )}
    </section>
  );
}

interface HubScopeProps {
  status: HubStatus; todoist?: TodoistStatus; credentialRequest: number; refresh: () => Promise<boolean>;
}

function HubVault(props: HubScopeProps) {
  const [notice, setNotice] = useState<{ text: string; error?: boolean }>();
  const [linkDraft, setLinkDraft] = useState<HubStatus>();
  const { busy: linking, run: runLink } = useHubOperation();
  const { busy: refreshing, run: runRefresh } = useHubOperation();
  const { status, refresh } = props;
  const { hub, device } = status;
  // Link and unlink can change the server itself, so reconcile the vault's connection.
  const gate = useHubReview(status.vault, null, "connection");
  const draftMatches = !!linkDraft && linkDraft.hub === hub && linkDraft.device === device;
  const mutationsLocked = linking || !!gate.review;

  if (linkDraft && !draftMatches && !linking) setLinkDraft(undefined);

  const reconcile = () => {
    const marker = gate.current();
    if (!marker || marker.pending) return;
    void runRefresh(async () => {
      if (await refresh()) gate.resolve(marker);
    }, () => {}, () => {});
  };
  const link = (input: Parameters<typeof hostHubLink>[0]) => {
    if (mutationsLocked) return;
    setNotice(undefined);
    void runLink(() => gate.track(() => hostHubLink(input), linkNeedsReview), () => {
      setLinkDraft(undefined);
      reconcile();
    }, (error) => {
      setLinkDraft(undefined);
      const message = linkOwnerChanged(error)
        ? "The vault owner changed. Review the current owner before linking."
        : `${credentialError(error, "Could not finish setup. Check the server URL, device name and admin secret.")} If the vault is linked, use Resume setup to finish the initial sync.`;
      setNotice({ text: message, error: true });
      if (linkNeedsReview(error)) reconcile();
      else void refresh();
    });
  };

  return (
    <>
      {notice && <HubFeedback error={notice.error}>{notice.text}</HubFeedback>}
      {gate.review && !gate.review.pending && (
        <div className="flex flex-wrap items-center gap-2">
          <HubFeedback error>Confirm the current server status before making another change.</HubFeedback>
          <Button size="sm" variant="outline" disabled={refreshing} onClick={reconcile}>
            {refreshing ? "Checking status…" : "Check latest status"}
          </Button>
        </div>
      )}
      <HubScope key={JSON.stringify([hub, device])} {...props} notify={setNotice}
        mutationsLocked={mutationsLocked} reconcile={reconcile} track={gate.track} openLink={() => setLinkDraft(status)} />
      {linkDraft && (draftMatches || linking) && (
        <LinkHubDialog status={linkDraft} linking={linking} onSubmit={link} onClose={() => setLinkDraft(undefined)} />
      )}
    </>
  );
}

function HubScope({ status, todoist, credentialRequest, refresh, notify, mutationsLocked, reconcile, track, openLink }: HubScopeProps & {
  notify: (notice: { text: string; error?: boolean } | undefined) => void;
  mutationsLocked: boolean; reconcile: () => void; openLink: () => void;
  track: ReturnType<typeof useHubReview>["track"];
}) {
  const [requestedDialog, setDialog] = useState<"unlink" | "force" | "credential" | "credential-check">();
  const [check, setCheck] = useState<HubCheck & { checkedAt: Date }>();
  const [feedback, setFeedback] = useState<{ text: string; error?: boolean }>();
  const [unlinkFailed, setUnlinkFailed] = useState(false);
  const [handledCredentialRequest, setHandledCredentialRequest] = useState(credentialRequest);
  const { busy, run } = useHubOperation();
  const { hub, vault } = status;
  const target = hub ? { url: hub, vault } : null;
  const dialog = (!mutationsLocked || busy) && (hub && credentialRequest !== handledCredentialRequest ? "credential" : requestedDialog);
  const credential = useQuery<HubTodoistCredential>({
    queryKey: qk.hub.todoistCredential(vault, hub),
    enabled: false,
  }).data;
  const receivedTodoist = todoist?.source === "hub" && todoist.hub_reported === true ? todoist : undefined;
  const reportedMissing = !!receivedTodoist && hubTodoistCredentialMissing(receivedTodoist);
  const missingTodoist = reportedMissing && !credential?.present;
  const credentialAction = todoistCredentialAction(credential, missingTodoist);

  const doCheck = () => {
    if (!hub) return;
    setFeedback(undefined);
    setCheck(undefined);
    void run(() => hostHubCheck(hub), (result) => {
      setCheck({ ...result, checkedAt: new Date() });
      refresh();
    }, () => {
      setFeedback({ error: true, text: "The connection check did not complete." });
    });
  };
  const sync = () => {
    if (!target || mutationsLocked) return;
    setFeedback(undefined);
    void run(() => track(() => hostHubSyncNow(target)), () => {
      reconcile();
      setFeedback({ text: "Sync pass finished. See Sync details for any changes that need attention." });
    }, (error) => {
      if (uncertainOutcome(error)) reconcile();
      else void refresh();
      setFeedback({
        error: true,
        text: uncertainOutcome(error) ? "The result is unknown. Check the latest sync status before trying again." :
          error instanceof Error ? error.message : "The sync pass failed.",
      });
    });
  };
  const close = () => {
    setHandledCredentialRequest(credentialRequest);
    setDialog(undefined);
  };
  const unlink = (force: boolean) => {
    if (!target || mutationsLocked) return;
    setFeedback(undefined);
    void run(() => track(
      () => hostHubUnlink({ ...target, force: force || undefined }),
      (error) => error instanceof CallError && error.kind === "outcome_unknown",
    ), (result) => {
      close();
      reconcile();
      notify({ text: result?.notice ?? "Vault unlinked." });
    }, (error) => {
      close();
      const hubUnavailable = error instanceof CallError && error.kind === "hub_unreachable";
      const needsReview = !hubUnavailable && uncertainOutcome(error);
      setUnlinkFailed(!needsReview);
      if (needsReview) reconcile();
      else void refresh();
      setFeedback({
        error: true,
        text: hubUnavailable ? "The remote server could not be reached. Retry or force unlink."
          : uncertainOutcome(error) ? "The result is unknown. Check the current connection before trying again."
            : error instanceof Error ? error.message : "Could not unlink the vault.",
      });
    });
  };
  const localDevice = isMac ? "this Mac" : "this device";

  return (
    <>
      <HubPanel
        title="Connection"
        description={target ? `${target.url} · ${status.device ?? vaultName(vault)}` : `Link ${vaultName(vault)} to a server you’ve already deployed.`}
        action={<span className="rounded-full bg-muted px-2.5 py-1 text-xs">{target ? "Linked" : "Not linked"}</span>}
      >
        {target ? (
          <>
            <Row label="Server health">
              {check ? <>
                {check.health === "healthy" ? "Healthy" : "Unhealthy or unreachable"}
                <span className="text-xs text-muted-foreground"> · Checked {timestampLabel(check.checkedAt)}</span>
              </> : "Not checked"}
            </Row>
            <Row label="Device authorization">
              {check ? { authorized: "Authorized", unauthorized: "Unauthorized", unknown: "Unknown" }[check.authorization] : "Not checked"}
            </Row>
            <Row label="Connection actions">
              <div className="flex flex-wrap gap-2">
                <Button size="sm" variant="outline" disabled={busy} onClick={doCheck}>Check connection</Button>
                <Button size="sm" variant="outline" disabled={busy || mutationsLocked} onClick={() => setDialog("unlink")}>Unlink</Button>
                <Button size="sm" variant="outline" disabled={busy || mutationsLocked} onClick={openLink}>Resume setup</Button>
                {unlinkFailed && <Button size="sm" variant="destructive" disabled={busy || mutationsLocked} onClick={() => setDialog("force")}>Force unlink</Button>}
              </div>
              {busy && <HubFeedback>Contacting the remote server…</HubFeedback>}
            </Row>
          </>
        ) : (
          <Row label="Server for this vault">
            <Button size="sm" disabled={mutationsLocked} onClick={openLink}>Add server</Button>
          </Row>
        )}
        {feedback && <div className="px-4 py-2"><HubFeedback error={feedback.error}>{feedback.text}</HubFeedback></div>}
      </HubPanel>
      {target && (
        <>
          <HubPanel title="Task sync"
            description={status.last_success ? `Last successful sync ${time(status.last_success)}` : "No successful task sync yet."}
            action={<Button size="sm" variant="outline" disabled={busy || mutationsLocked} onClick={sync}>Sync now</Button>}>
            <Row label="Pending changes">{status.unsynced}</Row>
            {status.last_error && <Row label="Last sync error"><HubFeedback error>{status.last_error}</HubFeedback></Row>}
            <details className="px-4 py-3 text-xs">
              <summary className="cursor-pointer">Sync details</summary>
              <dl className="mt-2 grid grid-cols-[1fr_auto] gap-x-3 gap-y-1">
                <dt>Conflicts</dt><dd>{status.conflicts}</dd>
                <dt>Refused changes</dt><dd>{status.refused.length}</dd>
                <dt>Held deletes</dt><dd>{status.held_deletes.length}</dd>
                <dt>Skipped changes</dt><dd>{status.skipped.length}</dd>
                <dt>Lost claims</dt><dd>{status.lost_claims.length}</dd>
              </dl>
              {(status.refused.length + status.skipped.length + status.held_deletes.length + status.lost_claims.length > 0) && (
                <ul className="mt-3 list-disc space-y-1 break-words pl-4 text-muted-foreground">
                  {[...status.refused, ...status.skipped].map(({ what, reason }, i) => <li key={i}>{what}: {reason}</li>)}
                  {status.held_deletes.map((id) => <li key={`delete-${id}`}>Delete held for {id}</li>)}
                  {status.lost_claims.map(({ id, holder }, i) => <li key={`claim-${i}`}>{id} is claimed by {holder}</li>)}
                </ul>
              )}
            </details>
          </HubPanel>
          <RemoteHubTokens target={target} mutationsLocked={mutationsLocked} />
        </>
      )}
      <HubPanel title="Todoist"
        description={target
          ? missingTodoist ? "Todoist sync paused · enter your Todoist API token to resume."
            : reportedMissing ? "A token is present. Waiting for the remote server’s next Todoist run."
            : receivedTodoist?.state === "off" ? "Todoist sync is switched off on the remote server."
              : receivedTodoist?.last_error ? receivedTodoist.last_error
                : receivedTodoist?.last_ok ? `Last successful Todoist sync ${time(receivedTodoist.last_ok)}`
                  : "Waiting for a Todoist status report from the remote server."
          : todoist?.source !== "hub" && todoist?.config.configured
            ? !todoist.config.background || todoist.config.interval_secs === 0
              ? "Local Todoist background sync is off."
              : `Todoist background sync runs on ${localDevice}.`
            : "Configure local Todoist sync in Todoist settings."}
        action={target ? (
          <div className="flex flex-wrap gap-2">
            <Button size="sm" variant="outline" disabled={mutationsLocked} onClick={() => setDialog("credential-check")}>
              Check credential status
            </Button>
            {credential?.writable !== false && (
              <Button size="sm" variant={missingTodoist ? "default" : "outline"} disabled={mutationsLocked}
                onClick={() => setDialog("credential")}>{credentialAction}</Button>
            )}
          </div>
        ) : <Button size="sm" variant="outline" onClick={() => goToSettingsSection("todoist")}>View Todoist settings</Button>}
      >
        {target && <Row label="Credential">{credential ? todoistCredentialLabel(credential) : "Status requires the server admin secret."}</Row>}
      </HubPanel>
      {(dialog === "unlink" || dialog === "force") && (
        <HubDialog
          title={dialog === "force" ? `Force unlink ${vaultName(vault)}?` : `Unlink ${vaultName(vault)}?`}
          description={dialog === "force"
            ? "Pending changes or changes held by the server can be stranded. The device token remains valid, and local Todoist background sync stays off if configured."
            : "Shards runs a final sync and asks the remote server to hand back any Todoist sync it owns for this device."}
          busy={busy} onClose={close}
        >
          <p className="text-xs text-muted-foreground">{status.unsynced} pending changes</p>
          <HubDialogActions onCancel={close} disabled={busy}>
            <Button type="button" variant="destructive" disabled={busy} onClick={() => unlink(dialog === "force")}>
              {busy ? "Unlinking…" : dialog === "force" ? "Force unlink" : "Unlink vault"}
            </Button>
          </HubDialogActions>
        </HubDialog>
      )}
      {target && (
        <RemoteHubTodoistDialog target={target}
          mode={dialog === "credential" ? "edit" : dialog === "credential-check" ? "check" : undefined}
          action={credentialAction} mutationsLocked={mutationsLocked} onClose={close} onSaved={refresh} />
      )}
    </>
  );
}

function LinkHubDialog({ status, linking, onClose, onSubmit }: {
  status: HubStatus; linking: boolean; onClose: () => void;
  onSubmit: (input: Parameters<typeof hostHubLink>[0]) => void;
}) {
  const [url, setUrl] = useState(status.hub ?? "");
  const [probe, setProbe] = useState("");
  const { busy: checking, run } = useHubOperation();
  const busy = checking || linking;
  const localDevice = isMac ? "This Mac" : "This device";
  const checked = () => {
    setProbe("");
    void run(() => hostHubCheck(url.trim()), (reply) => {
      setProbe(reply.health === "healthy" ? "Server is healthy." : "Could not reach a healthy server.");
    }, () => {
      setProbe("Could not check the server. Check the URL and try again.");
    });
  };

  const submit = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (busy || !status.owner) return;
    const form = event.currentTarget;
    const fields = new FormData(form);
    const device = String(fields.get("device") ?? "").trim();
    const admin_secret = takeSecret(form, "admin_secret");
    if (!device || !admin_secret) return;
    onSubmit({
      url: url.trim(), vault: status.vault, device, admin_secret,
      expected_owner: status.owner, todoist_configured: status.todoist_configured,
    });
  };

  return (
    <HubDialog title={status.linked ? "Resume remote server setup" : "Add remote server"}
      description={status.owner ? `Link ${vaultName(status.vault)} as ${status.owner}.` : "Set your vault’s owner identity before linking."}
      busy={busy} onClose={onClose}>
      <form onSubmit={submit} autoComplete="off">
        <div className="space-y-3">
          <HubField label="Server URL">
            <Input type="url" required placeholder="https://shards.example.com" readOnly={status.linked} disabled={busy}
              value={url} onChange={(event) => { setUrl(event.target.value); setProbe(""); }} />
          </HubField>
          <div className="flex flex-wrap items-center gap-2">
            <Button type="button" variant="outline" size="sm" onClick={checked} disabled={busy || !url.trim()}>Check server</Button>
            <HubFeedback>{probe}</HubFeedback>
          </div>
          <HubField label="Device name">
            <Input name="device" defaultValue={status.device ?? status.default_device} readOnly={status.linked} maxLength={64} required />
          </HubField>
          <AdminSecret />
          <p className="rounded-md border bg-muted/50 p-3 text-xs">
            Linking uploads tasks, owner, time zone and member names.
            {status.todoist_configured && ` ${localDevice} stops syncing with Todoist once linked. The remote server takes over after the task upload. Enter your Todoist API token again if the server needs it.`}
          </p>
        </div>
        <HubDialogActions onCancel={onClose} disabled={busy}>
          <Button type="submit" disabled={busy || !status.owner}>{busy ? "Working…" : "Link vault"}</Button>
        </HubDialogActions>
      </form>
    </HubDialog>
  );
}
