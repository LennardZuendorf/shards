import { useEffect, useLayoutEffect, useMemo, useSyncExternalStore } from "react";
import { nativeAgent, type AgentChange, type AgentSnapshot } from "@/lib/api/native-agent";
import { commandError } from "@/lib/command-error";

const POLL_MS = 300;
const IDLE_POLL_MS = 12_000;
const HISTORY_LIMIT = 12;

type Submission = {
  id: string;
  message: string;
  linkId: string;
  onAccepted: () => void;
};

type Turn = {
  id: string;
  message: string | null;
  text: string;
  state: AgentSnapshot["state"];
  reason: string | null;
};

type Thread = {
  snapshot: AgentSnapshot | null;
  turns: Turn[];
  pending: AgentChange["op"] | null;
  unresolved: Submission | null;
  checking: boolean;
  needsCheck: boolean;
  error: string | null;
};

const EMPTY: Thread = { snapshot: null, turns: [], pending: null, unresolved: null, checking: false, needsCheck: false, error: null };

export function useNativeChat(binding: string | null, vault: string | undefined, visibleRole: string | null | undefined) {
  const store = useMemo(() => binding && vault ? new ChatStore(vault) : null, [binding, vault]);
  useSyncExternalStore(store?.subscribe ?? subscribeNothing, store?.getVersion ?? zero, zero);

  useLayoutEffect(() => {
    if (!store) return;
    return () => store.invalidate();
  }, [store]);

  const running = store?.hasRunningTurn();
  useEffect(() => {
    if (!store || !running) return;
    const timer = setInterval(() => store.pollRunning(), POLL_MS);
    return () => clearInterval(timer);
  }, [store, running]);

  const visible = visibleRole === undefined ? undefined : store?.thread(visibleRole);
  const ready = visible?.snapshot?.state === "ready" && !visible.needsCheck;
  useEffect(() => {
    if (!store || !ready || visibleRole === undefined) return;
    const timer = setInterval(() => { void store.inspect(visibleRole, true); }, IDLE_POLL_MS);
    return () => clearInterval(timer);
  }, [store, ready, visibleRole]);

  return store;
}

const subscribeNothing = () => () => {};
const zero = () => 0;

class ChatStore {
  private scroll = new Map<string | null, { top: number; follow: boolean }>();
  private threads = new Map<string | null, Thread>();
  private listeners = new Set<() => void>();
  private requests = new Map<string | null, object>();
  private version = 0;
  private vault: string;

  constructor(vault: string) {
    this.vault = vault;
  }

  subscribe = (listener: () => void) => {
    this.listeners.add(listener);
    return () => { this.listeners.delete(listener); };
  };

  getVersion = () => this.version;

  invalidate() {
    this.requests.clear();
  }

  thread(role: string | null): Thread {
    return this.threads.get(role) ?? EMPTY;
  }

  scrollPosition(role: string | null) {
    return this.scroll.get(role);
  }

  saveScrollPosition(role: string | null, top: number, follow: boolean) {
    this.scroll.set(role, { top, follow });
  }

  hasRunningTurn() {
    return [...this.threads.values()].some((thread) => thread.snapshot?.state === "running" && !thread.needsCheck);
  }

  pollRunning() {
    for (const [role, thread] of this.threads) {
      if (thread.snapshot?.state === "running" && !thread.needsCheck && !thread.pending) void this.inspect(role, true);
    }
  }

  private update(role: string | null, patch: Partial<Thread>) {
    this.threads.set(role, { ...this.thread(role), ...patch });
    this.version++;
    for (const listener of this.listeners) listener();
  }

  private apply(role: string | null, snapshot: AgentSnapshot, stopped = false, feedback: string | null = null) {
    const thread = this.thread(role);
    const submission = thread.unresolved;
    const accepted = submission && snapshot.linkId === submission.linkId && snapshot.requestId === submission.id;
    let turns = thread.turns;
    if (snapshot.linkId && thread.snapshot?.linkId !== snapshot.linkId) turns = [];
    if (snapshot.requestId) {
      const previous = turns.find((turn) => turn.id === snapshot.requestId);
      const turn = {
        id: snapshot.requestId,
        message: accepted ? submission.message : previous?.message ?? null,
        text: snapshot.text,
        state: snapshot.state,
        reason: snapshot.reason,
      };
      turns = previous ? turns.map((entry) => entry === previous ? turn : entry) : [...turns, turn].slice(-HISTORY_LIMIT);
    } else if (!snapshot.linkId) {
      turns = turns.map((turn) => turn.state === "running" ? { ...turn, state: "stopped", reason: stopped ? "cancelled" : "disconnected" } : turn);
    }

    const unresolved = accepted || stopped || snapshot.linkId !== submission?.linkId ? null : submission;
    this.update(role, {
      snapshot, turns, unresolved, pending: null, checking: false, needsCheck: !!unresolved,
      error: unresolved ? "The send is unconfirmed. Check the conversation again or stop the adapter." :
        submission && !accepted && !stopped ? "Couldn’t confirm the send. Your draft is still here." : feedback,
    });
    if (accepted) submission.onAccepted();
  }

  async inspect(role: string | null, poll = false, feedback: string | null = null) {
    const thread = this.thread(role);
    if (thread.pending || this.requests.has(role)) return;
    const linkId = thread.snapshot?.linkId;
    const request = {};
    this.requests.set(role, request);
    const current = () => this.requests.get(role) === request;
    if (!poll) this.update(role, { checking: true });
    try {
      const recipient = { vault: this.vault, role };
      const result = await nativeAgent(recipient, poll && linkId ? { op: "poll", linkId } : { op: "inspect" });
      if (!current()) return;
      if (result && "state" in result) {
        const previous = thread.snapshot;
        if (!poll || !previous || previous.state !== result.state || previous.turn !== result.turn ||
          previous.requestId !== result.requestId || previous.linkId !== result.linkId || previous.text !== result.text ||
          previous.error !== result.error || previous.reason !== result.reason) {
          this.apply(role, result, false, feedback);
        }
      } else if (poll) {
        this.requests.delete(role);
        await this.inspect(role);
      } else this.update(role, { checking: false, needsCheck: true, error: result?.error ?? "Couldn’t check the conversation." });
    } catch (error) {
      if (!current()) return;
      if (poll) {
        this.requests.delete(role);
        await this.inspect(role);
      } else this.update(role, { checking: false, needsCheck: true, error: commandError(error) });
    } finally {
      if (current()) this.requests.delete(role);
    }
  }

  async link(role: string | null) {
    const thread = this.thread(role);
    if (!thread.snapshot || thread.snapshot.linkId || thread.pending || thread.checking || thread.needsCheck) return;
    await this.change(role, { op: "link" });
  }

  async stop(role: string | null) {
    const thread = this.thread(role);
    if (!thread.snapshot?.linkId || thread.pending === "stop") return;
    await this.change(role, { op: "stop", linkId: thread.snapshot.linkId });
  }

  async ask(role: string | null, prompt: string, message: string, onAccepted: () => void) {
    const thread = this.thread(role);
    const snapshot = thread.snapshot;
    if (!snapshot?.linkId || !canSend(thread) || !message.trim()) return;
    const submission = { id: crypto.randomUUID(), linkId: snapshot.linkId, message, onAccepted };
    await this.change(role, { op: "ask", requestId: submission.id, linkId: snapshot.linkId, prompt, turn: snapshot.turn }, submission);
  }

  private async change(role: string | null, operation: AgentChange, submission?: Submission) {
    const { op } = operation;
    const before = this.thread(role);
    const request = {};
    this.requests.set(role, request);
    const current = () => this.requests.get(role) === request;
    // A mutation supersedes an in-flight poll or inspection for this recipient.
    this.update(role, { pending: op, checking: false, error: null, unresolved: submission ?? before.unresolved });
    try {
      const recipient = { vault: this.vault, role };
      const result = await nativeAgent(recipient, operation);
      if (!current()) return;
      if (result && "state" in result && (!submission || (result.linkId === submission.linkId && result.requestId === submission.id))) {
        this.apply(role, result, op === "stop");
      } else if (result && !("state" in result)) {
        this.update(role, { pending: null, unresolved: submission ? null : before.unresolved, error: result.error, needsCheck: true });
        this.requests.delete(role);
        await this.inspect(role, false, result.error);
      } else if (!result && op === "link") {
        this.update(role, { pending: null });
      } else {
        throw new Error("The agent response could not be verified.");
      }
    } catch (error) {
      if (!current()) return;
      this.update(role, { pending: null, needsCheck: true, error: commandError(error) });
      this.requests.delete(role);
      await this.inspect(role);
    } finally {
      if (current()) this.requests.delete(role);
    }
  }
}

export function canSend(thread: Thread) {
  const state = thread.snapshot?.state;
  return !thread.pending && !thread.checking && !thread.needsCheck && (state === "linked" || state === "ready");
}
