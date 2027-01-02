import { ArrowUpIcon, Link2Icon, MessageSquareIcon, RotateCwIcon, SquareIcon } from "lucide-react";
import { useLayoutEffect, useRef, type ReactNode } from "react";
import { Button } from "@/components/ui/button";
import { Kbd } from "@/components/shared/Kbd";
import { cn } from "@/lib/utils";
import { canSend, type useNativeChat } from "./native-chat";

type Store = NonNullable<ReturnType<typeof useNativeChat>>;
type Thread = ReturnType<Store["thread"]>;

const threadStatus = (thread: Thread) => {
  if (thread.pending === "link") return "Waiting for adapter selection";
  if (thread.pending === "stop") return "Stopping adapter";
  if (thread.pending === "ask") return "Sending message";
  if (thread.checking) return "Checking conversation";
  if (thread.needsCheck) return "Conversation needs a check";
  switch (thread.snapshot?.state) {
    case "linked": return "Adapter linked";
    case "running": return "Turn running";
    case "ready": return "Ready for follow-up";
    case "failed": return "Adapter failed";
    case "stopped": return thread.snapshot.reason === "expired" ? "Session expired" :
      thread.snapshot.reason === "binding_changed" ? "Workspace or role changed" : "Adapter stopped";
    case "unlinked": return "No adapter linked";
    default: return "Checking conversation";
  }
};

const partialStatus = (state: Thread["turns"][number]["state"], reason: string | null) => {
  if (state === "failed") return "The adapter ended with an error.";
  if (reason === "cancelled") return "Stopped.";
  if (reason === "disconnected") return "Session disconnected.";
  if (reason === "max_tokens") return "The adapter reached its output limit.";
  if (reason === "max_turn_requests") return "The adapter reached its request limit.";
  if (reason === "refusal") return "The adapter declined the request.";
  return null;
};

export function NativeChat({
  store, role, recipient, unavailable, controls, composer, ready, onSend, focusMessage,
}: {
  store: Store;
  role: string | null;
  recipient: string;
  unavailable: boolean;
  controls: ReactNode;
  composer: ReactNode;
  ready: boolean;
  onSend: () => void;
  focusMessage: () => void;
}) {
  const thread = store.thread(role);
  const { snapshot, turns, pending, checking, needsCheck } = thread;
  const transcript = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    const viewport = transcript.current;
    const previous = store.scrollPosition(role);
    if (viewport) viewport.scrollTop = previous?.follow === false ? previous.top : viewport.scrollHeight;
  }, [store, role, turns]);

  const linked = Boolean(snapshot?.linkId);
  const canLink = !unavailable && !linked && snapshot && !needsCheck && !checking && !pending;
  const sendEnabled = !unavailable && ready && canSend(thread);

  return (
    <>
      <div className="shrink-0 border-b border-border/70 px-4 py-3">
        <div className="flex flex-wrap items-center justify-between gap-2">
          {controls}
        </div>
        <div className="mt-2 flex min-w-0 items-center gap-2 text-xs text-muted-foreground">
          <span aria-hidden="true" className={cn("size-1.5 shrink-0 rounded-full bg-muted-foreground/60", (snapshot?.state === "running" || snapshot?.state === "ready") && "bg-primary")} />
          <span className="shrink-0" role="status">{threadStatus(thread)}</span>
          {snapshot?.adapter && <span className="truncate border-l border-border pl-2 font-mono" title={snapshot.adapter}>{snapshot.adapter}</span>}
        </div>
        {unavailable && <p className="mt-2 text-xs text-muted-foreground" role="status">This role is unavailable. Choose a recipient to open chat.</p>}
        {(thread.error || snapshot?.error) && <p className="mt-2 wrap-anywhere text-xs text-destructive" role="alert">{thread.error ?? snapshot?.error}</p>}
      </div>

      <div
        ref={transcript}
        className="min-h-0 flex-1 overflow-y-auto overscroll-contain px-4 py-4"
        role="region"
        aria-label="Conversation"
        data-native-transcript=""
        tabIndex={0}
        onScroll={(event) => {
          const { scrollHeight, scrollTop, clientHeight } = event.currentTarget;
          store.saveScrollPosition(role, scrollTop, scrollHeight - scrollTop - clientHeight < 48);
        }}
      >
        {turns.length === 0 ? (
          <div className="flex min-h-full items-center justify-center py-4 text-center">
            <div className="max-w-72 space-y-2">
              <MessageSquareIcon aria-hidden="true" className="mx-auto mb-3 size-5 text-muted-foreground" />
              <p className="font-medium">{linked ? `Ask ${recipient}` : "Chat with a local adapter"}</p>
              <p className="text-xs leading-relaxed text-muted-foreground">{linked
                ? "Send a message to begin. Follow-ups stay with this session while it’s active."
                : "Choose a reviewed text-only ACP executable. You’ll confirm the file and its access before linking."}</p>
            </div>
          </div>
        ) : (
          <ol className="space-y-5">
            {turns.map((turn) => {
              const note = partialStatus(turn.state, turn.reason);
              return (
                <li key={turn.id} className="space-y-3">
                  {turn.message !== null && <div className="ml-9 rounded-xl border border-border/70 bg-muted/35 px-3 py-2.5">
                    <div className="mb-1 text-xs font-medium text-muted-foreground">You</div>
                    <div className="wrap-anywhere whitespace-pre-wrap leading-relaxed">{turn.message}</div>
                  </div>}
                  <div className="border-l border-border py-0.5 pl-3">
                    <div className="mb-1 text-xs font-medium text-muted-foreground">{recipient}</div>
                    <div className="wrap-anywhere whitespace-pre-wrap leading-relaxed">{turn.text}</div>
                    {note && <p className="mt-1 text-xs text-muted-foreground">{note}</p>}
                    {!turn.text && turn.state === "ready" && !note && <p className="text-xs text-muted-foreground">The adapter returned an empty reply.</p>}
                  </div>
                </li>
              );
            })}
          </ol>
        )}
      </div>

      <div className="shrink-0 space-y-3 border-t border-border/70 p-4">
        {composer}
        <div className="flex flex-wrap items-center gap-2">
          {needsCheck && !unavailable && <Button variant="outline" size="sm" disabled={checking || !!pending} onClick={() => void store.inspect(role)}>
            <RotateCwIcon /> Check session
          </Button>}
          {linked && <Button variant="outline" size="sm" disabled={pending === "stop"} onClick={() => { focusMessage(); void store.stop(role); }}><SquareIcon /> Stop</Button>}
          <div className="ml-auto flex items-center gap-2">
            {canLink ? <Button size="sm" onClick={() => { focusMessage(); void store.link(role); }}><Link2Icon /> Link adapter</Button> :
              <Button size="sm" aria-label="Send" disabled={!sendEnabled} onClick={onSend}>
                <ArrowUpIcon /> Send <Kbd keys="mod+enter" inverted className="ml-1" />
              </Button>}
          </div>
        </div>
      </div>
    </>
  );
}
