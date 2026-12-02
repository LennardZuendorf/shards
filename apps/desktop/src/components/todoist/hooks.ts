/**
 * Todoist actions for the sidebar row and the Settings panel: one sync at a time, one place that
 * words the outcome. Every action resolves (never throws) so a click handler cannot leak a
 * rejection; failures are toasted and returned for an inline message.
 */
import { useIsMutating, useMutation, useQueryClient } from "@tanstack/react-query";
import { useCallback } from "react";
import { toast } from "sonner";
import { hostTodoistConnect, hostTodoistSync, hostTodoistTokenClear } from "@/lib/api";
import { qk } from "@/lib/query";
import { navigate, paths } from "@/lib/router";
import { CallError } from "@/lib/transport";
import { connectOutcomeMessage, syncErrorMessage, syncOutcomeMessage, tokenSourceLabel } from "@/lib/todoist";
import type { TodoistConnectOutcome, TodoistSyncResult } from "@/lib/types";

const SYNC_KEY = ["todoist", "sync"] as const;

/** Is a sync started from this window running? Shared by every component that asks. */
export function useTodoistSyncing(): boolean {
  return useIsMutating({ mutationKey: SYNC_KEY }) > 0;
}

/**
 * Opens Settings and scrolls to the Todoist panel. The Settings route loads lazily, so the panel
 * may not exist yet: look for it every 50 ms for a second.
 */
export function openTodoistSettings() {
  navigate(paths.settings());
  let tries = 0;
  const look = () => {
    const el = document.getElementById("settings-todoist");
    if (el) el.scrollIntoView({ block: "start" });
    else if (++tries < 20) setTimeout(look, 50);
  };
  setTimeout(look, 50);
}

export type ActionResult<T = void> = { ok: true; value: T } | { ok: false; kind: string; message: string };

const failure = (e: unknown): { ok: false; kind: string; message: string } =>
  e instanceof CallError
    ? { ok: false, kind: e.kind, message: syncErrorMessage(e.kind, e.message) }
    : { ok: false, kind: "other", message: e instanceof Error ? e.message : String(e) };

export function useTodoistActions() {
  const client = useQueryClient();
  const refetchStatus = useCallback(() => client.invalidateQueries({ queryKey: qk.todoist.status }), [client]);

  const syncMutation = useMutation({
    mutationKey: SYNC_KEY,
    mutationFn: hostTodoistSync,
    meta: { silent: true },
    // The sync wrote the status file and may have written tasks.
    onSettled: () => {
      void refetchStatus();
      void client.invalidateQueries({ queryKey: qk.tasks.all });
    },
  });
  const setMutation = useMutation({
    mutationFn: hostTodoistConnect,
    meta: { silent: true },
    // The connect stored the token, wrote the `[todoist]` defaults and synced.
    onSettled: () => {
      void refetchStatus();
      void client.invalidateQueries({ queryKey: qk.tasks.all });
    },
  });
  const clearMutation = useMutation({ mutationFn: hostTodoistTokenClear, meta: { silent: true }, onSettled: () => void refetchStatus() });

  /** One blocking sync on the host. A held lock is a result (`busy`), not an error. */
  const sync = useCallback(async (): Promise<ActionResult<TodoistSyncResult>> => {
    try {
      const value = await syncMutation.mutateAsync();
      const m = syncOutcomeMessage(value);
      toast[m.tone](m.text);
      return { ok: true, value };
    } catch (e) {
      const f = failure(e);
      toast.error(f.message);
      return f;
    }
  }, [syncMutation]);

  /** Store the token and set the integration up; the value leaves in the request and nowhere else. */
  const connect = useCallback(
    async (token: string): Promise<ActionResult<TodoistConnectOutcome>> => {
      try {
        const value = await setMutation.mutateAsync(token);
        const m = connectOutcomeMessage(value);
        toast[m.tone](m.text);
        return { ok: true, value };
      } catch (e) {
        const f = failure(e);
        toast.error(f.message);
        return f;
      }
    },
    [setMutation],
  );

  const removeToken = useCallback(async (): Promise<ActionResult> => {
    try {
      const info = await clearMutation.mutateAsync();
      if (info.present) toast.warning(`Stored token removed. A token is still set: ${tokenSourceLabel(info.source)}`);
      else toast.success("Token removed");
      return { ok: true, value: undefined };
    } catch (e) {
      const f = failure(e);
      toast.error(f.message);
      return f;
    }
  }, [clearMutation]);

  return { sync, connect, removeToken, savingToken: setMutation.isPending, removingToken: clearMutation.isPending };
}
