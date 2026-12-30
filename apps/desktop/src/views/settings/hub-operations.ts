import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useLayoutEffect, useRef, useState } from "react";
import { CallError } from "@/lib/transport";

export function goToSettingsSection(id: string) {
  const section = document.getElementById(`settings-${id}`);
  section?.scrollIntoView?.({ block: "start" });
  section?.focus({ preventScroll: true });
}

export function takeSecret(form: HTMLFormElement, name: string) {
  const input = form.elements.namedItem(name);
  if (!(input instanceof HTMLInputElement)) return "";
  const value = input.value.trim();
  input.value = "";
  return value;
}

/** These actions can carry secrets. Keep inputs and results out of TanStack's mutation cache. */
export function useHubOperation() {
  const [busy, setBusy] = useState(false);
  const mounted = useRef(false);
  const running = useRef(false);
  useLayoutEffect(() => {
    mounted.current = true;
    return () => { mounted.current = false; };
  }, []);

  const run = async <T,>(
    operation: (isActive: () => boolean) => Promise<T>,
    done: (value: T) => void,
    failed: (error: unknown) => void,
  ) => {
    if (running.current) return;
    running.current = true;
    setBusy(true);
    try {
      const result = await operation(() => mounted.current);
      if (mounted.current) done(result);
    } catch (error) {
      if (mounted.current) failed(error);
    } finally {
      running.current = false;
      if (mounted.current) setBusy(false);
    }
  };
  return { busy, run };
}

export function uncertainOutcome(error: unknown) {
  return error instanceof CallError && ["outcome_unknown", "hub_unreachable"].includes(error.kind);
}

export const HUB_REVIEW_KEY = "remote-server-review";
type Review = { id: symbol; pending: boolean };

/** The session cache carries only the review marker, never operation inputs or results. */
export function useHubReview(vault: string, server: string | null, action: "connection" | "tokens" | "todoist") {
  const client = useQueryClient();
  const key = [HUB_REVIEW_KEY, vault, server, action] as const;
  const review = useQuery<Review | null>({ queryKey: key, enabled: false, gcTime: Infinity }).data;
  const current = () => client.getQueryData<Review | null>(key);
  const resolve = (marker: Review | null | undefined) => {
    if (marker && !marker.pending) {
      client.setQueryData<Review | null>(key, (latest) => latest?.id === marker.id ? null : latest);
    }
  };
  const track = async <T,>(
    operation: (isCurrent: () => boolean) => Promise<T>,
    reviewError = uncertainOutcome,
    reviewSuccess: (value: T) => boolean = () => true,
  ): Promise<T> => {
    if (current()) throw new CallError("conflict", "Review the previous remote server action first.");
    const id = Symbol();
    client.setQueryData<Review>(key, { id, pending: true });
    const finish = (needsReview: boolean) => {
      client.setQueryData<Review | null>(key, (latest) =>
        latest?.id === id ? needsReview ? { id, pending: false } : null : latest);
    };
    try {
      const result = await operation(() => current()?.id === id);
      finish(reviewSuccess(result));
      return result;
    } catch (error) {
      finish(reviewError(error));
      throw error;
    }
  };
  return { review, current, resolve, track };
}

export function credentialError(error: unknown, fallback: string) {
  // Avoid echoing raw upstream responses from operations that took a credential.
  if (error instanceof CallError) {
    if (error.kind === "hub_error" && /HTTP (401|403)\b/.test(error.message)) return "The server did not accept the admin secret.";
    if (error.kind === "hub_unreachable" || error.offline) return "The remote server could not be reached.";
    if (error.kind === "outcome_unknown") return "The result is unknown. Refresh the server state before retrying.";
  }
  return fallback;
}

export const selectClass = "h-9 w-full rounded-md border bg-background px-2 text-sm focus-visible:outline-ring";
