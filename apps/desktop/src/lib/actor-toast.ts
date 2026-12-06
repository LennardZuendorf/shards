import { toast } from "sonner";

/** One toast at a time, 4 seconds (brand v3 § Toast). */
export const TOAST_VISIBLE = 1;
export const TOAST_MS = 4000;

export interface ActorEvent {
  actor: string;
  /** Plain past-tense verb: "finished", "claimed", "released". */
  verb: string;
  id: string;
  /** Ids this event unblocked (a finish). */
  unblocked?: readonly string[];
}

/** "claude-code finished t-XV9Q · unblocked t-H99K": the actor comes first, the only separator is "·". */
export function actorToastText(e: ActorEvent): string {
  const head = `${e.actor} ${e.verb} ${e.id}`;
  return e.unblocked?.length ? `${head} · unblocked ${e.unblocked.join(", ")}` : head;
}

/** Toast only what another actor did; the acting identity never toasts its own work. */
export function actorToast(e: ActorEvent, me: string | null | undefined): string | number | null {
  if (!e.actor || e.actor === me) return null;
  return toast(actorToastText(e), { duration: TOAST_MS });
}
