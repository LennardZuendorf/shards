import { useQueryClient } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import {
  hostHubTodoistSet, hostHubTodoistStatus, type HubTarget, type HubTodoistCredential,
} from "@/lib/api/hub";
import { qk } from "@/lib/query";
import { CallError } from "@/lib/transport";
import { AdminSecret, HubDialog, HubDialogActions, HubFeedback, HubField } from "./hub-parts";
import { credentialError, takeSecret, uncertainOutcome, useHubOperation, useHubReview } from "./hub-operations";

type SaveResult =
  | { kind: "stored" | "confirm_override" | "unwritable"; credential: HubTodoistCredential }
  | { kind: "cancelled" };

export function RemoteHubTodoistDialog({ target, mode, action, mutationsLocked, onClose, onSaved }: {
  target: HubTarget;
  mode?: "edit" | "check";
  action: string;
  mutationsLocked: boolean;
  onClose: () => void;
  onSaved: () => void;
}) {
  const client = useQueryClient();
  const { busy, run } = useHubOperation();
  const [confirmOverride, setConfirmOverride] = useState(false);
  const [error, setError] = useState("");
  const gate = useHubReview(target.vault, target.url, "todoist");
  const needsReview = !!gate.review && !gate.review.pending;
  const checking = mode === "check" || needsReview;
  const close = () => {
    setError("");
    setConfirmOverride(false);
    onClose();
  };
  const publish = (credential: HubTodoistCredential) => {
    client.setQueryData(qk.hub.todoistCredential(target.vault, target.url), credential);
  };
  const submit = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    const marker = gate.current();
    if (busy || marker?.pending || ((mutationsLocked || marker) && !checking)) return;
    const token = takeSecret(event.currentTarget, "token");
    const admin_secret = takeSecret(event.currentTarget, "admin_secret");
    if (!admin_secret || (!checking && !token)) return;
    setError("");
    const admin = { ...target, admin_secret };

    if (checking) {
      void run(() => hostHubTodoistStatus(admin), (result) => {
        publish(result);
        gate.resolve(marker);
        close();
        toast.success(needsReview
          ? "Credential status checked. Review the latest Todoist run before saving another token."
          : "Todoist credential status checked.");
      }, (error) => setError(credentialError(error, "Could not check the Todoist credential status.")));
      return;
    }

    let dispatched = false;
    void run((isActive) => gate.track(async (isCurrent): Promise<SaveResult> => {
      const current = await hostHubTodoistStatus(admin);
      if (!isActive() || !isCurrent()) return { kind: "cancelled" };
      if (!current.writable) return { kind: "unwritable", credential: current };
      if (current.source === "deployment" && !confirmOverride) return { kind: "confirm_override", credential: current };
      try {
        dispatched = true;
        return { kind: "stored", credential: await hostHubTodoistSet({
          ...admin, token,
          override_deployment: current.source === "deployment" && confirmOverride ? true : undefined,
        }) };
      } catch (error) {
        if (error instanceof CallError && error.kind === "todoist_credential_conflict") {
          dispatched = false;
          if (!isActive()) return { kind: "cancelled" };
          const latest = await hostHubTodoistStatus(admin);
          if (!latest.writable) return { kind: "unwritable", credential: latest };
          if (latest.source === "deployment") return { kind: "confirm_override", credential: latest };
        }
        throw error;
      }
    }, (error) => dispatched && uncertainOutcome(error), (result) => result.kind === "stored"), (result) => {
      if (result.kind === "cancelled") return;
      publish(result.credential);
      if (result.kind === "confirm_override") {
        setConfirmOverride(true);
      } else if (result.kind === "unwritable") {
        setError("This server cannot store a Todoist token from the app. Manage the token in the server deployment settings.");
      } else {
        gate.resolve(gate.current());
        close();
        onSaved();
        toast.success("Todoist token saved on the remote server.");
      }
    }, (error) => {
      if (gate.current()) {
        setConfirmOverride(false);
        setError("The token may have been saved. Check the credential status before trying again.");
      } else {
        setError(credentialError(error, "Could not save this token. Check it and try again."));
      }
    });
  };
  if (!mode) return null;
  return (
    <HubDialog
      title={checking ? "Check Todoist credential" : confirmOverride ? "Replace Todoist API token" : action}
      description={checking
        ? `Check whether ${target.url} has a Todoist token, where it comes from and how to manage it.`
        : `The server at ${target.url} uses this token to sync with Todoist.`}
      busy={busy} onClose={close}
    >
      <form autoComplete="off" onSubmit={submit}>
        <div className="space-y-3">
          {confirmOverride && !checking && (
            <p className="rounded-md border bg-muted/50 p-3 text-xs">
              The server is using a token from its deployment settings. Reenter both credentials and confirm to make the app-managed token take precedence.
            </p>
          )}
          {!checking && (
            <HubField label="Todoist API token">
              <Input name="token" type="password" autoComplete="off" spellCheck={false} required />
            </HubField>
          )}
          <AdminSecret />
          <HubFeedback error={!!error}>{error || (needsReview && "The last save is unresolved. Check the current credential status first.")}</HubFeedback>
        </div>
        <HubDialogActions onCancel={close} disabled={busy}>
          <Button type="submit" disabled={busy || gate.review?.pending || (mutationsLocked && !checking)}>
            {busy ? "Working…" : checking ? "Check credential status" : confirmOverride ? "Override deployment token" : "Save token"}
          </Button>
        </HubDialogActions>
      </form>
    </HubDialog>
  );
}
