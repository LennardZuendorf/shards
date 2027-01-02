import { CopyIcon, FileTextIcon, MessageSquareIcon, PlusIcon, XIcon } from "lucide-react";
import { useEffect, useId, useLayoutEffect, useRef, useState, type ReactNode, type RefObject } from "react";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Sheet, SheetContent, SheetDescription, SheetHeader, SheetTitle } from "@/components/ui/sheet";
import { Textarea } from "@/components/ui/textarea";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import { useRenderReset } from "@/hooks/use-render-reset";
import type { AgentRole, HostStatus } from "@/lib/types";
import { supportsNativeAgent } from "@/lib/api/native-agent";
import { runtime } from "@/lib/transport";
import { isMac } from "@/lib/hotkeys";
import { useUnsaved } from "@/lib/unsaved";
import { cn } from "@/lib/utils";
import { NativeChat } from "./NativeChat";
import { canSend, useNativeChat } from "./native-chat";
import { HandoffContext } from "./handoff-context";
import { ASSISTANT, EMPTY_DRAFT, MODES, draftBelongsToReplacedWorkspace, handoffDraftKey, handoffRoles, handoffText, nativePrompt, roleEnvironment, roleLabel, taskExcerpt, type HandoffDraft, type TaskExcerpt } from "./handoff-draft";

const ASSISTANT_OPTION = JSON.stringify(null);
type DraftFields = Omit<HandoffDraft, "task">;
type SavedDraft = DraftFields & { revision: number };
const INITIAL_DRAFT: SavedDraft = { ...EMPTY_DRAFT, revision: 0 };
type Session = {
  request: number;
  binding: string | null;
  statusAtOpen: HostStatus | null | undefined;
  verifiedStatus?: HostStatus;
  verification: "pending" | "ready" | "failed" | "changed";
  unboundTask: boolean;
  role: string | null;
  task: TaskExcerpt | null;
  attached: string[];
  open: boolean;
};

export function HandoffComposer({
  children, status, loading, refresh,
}: {
  children: ReactNode;
  status: HostStatus | null | undefined;
  loading?: boolean;
  refresh?: () => Promise<HostStatus | null>;
}) {
  const [session, setSession] = useState<Session | null>(null);
  const [drafts, setDrafts] = useState<Record<string, SavedDraft>>({});
  const nextRequest = useRef(0);
  const messageRef = useRef<HTMLTextAreaElement>(null);
  // Refetch returns before the query observer may have published the same snapshot.
  const hostStatus = status === session?.statusAtOpen ? session?.verifiedStatus ?? status : status;
  const binding = hostStatus ? handoffDraftKey(hostStatus, null) : null;
  const vault = hostStatus?.vault;
  const workspace = hostStatus?.desktop_workspace;
  const desktopSession = hostStatus?.desktop_session;
  useRenderReset([vault, workspace], () => {
    if (!vault || !workspace) return;
    const entries = Object.entries(drafts);
    const retained = entries.filter(([key]) => !draftBelongsToReplacedWorkspace(key, vault, workspace));
    if (retained.length !== entries.length) setDrafts(Object.fromEntries(retained));
  });
  useUnsaved("agent-message:", Object.values(drafts).some(({ message }) => !!message.trim()));
  const desktop = runtime() === "tauri";
  const desktopBinding = binding && JSON.stringify([binding, desktopSession ?? null]);
  const capabilityKey = desktopBinding && JSON.stringify([desktopBinding, hostStatus?.version]);
  const [discovery, setDiscovery] = useState<{ key: string; supported: boolean } | null>(null);
  const supported = desktop && capabilityKey && discovery?.key === capabilityKey ? discovery.supported : null;
  const showChat = desktop && supported !== false;
  useEffect(() => {
    if (!desktop || !capabilityKey) return;
    let current = true;
    const finish = (available: boolean) => {
      if (current) setDiscovery({ key: capabilityKey, supported: available });
    };
    void supportsNativeAgent().then(finish, () => {
      if (current) setDiscovery((previous) => previous?.key === capabilityKey ? previous : { key: capabilityKey, supported: false });
    });
    return () => { current = false; };
  }, [desktop, capabilityKey, session?.request]);

  // Close the sheet on a rebind before it can expose or attach data under the new authority.
  if (session?.open && session.verification === "ready" && session.binding && session.binding !== binding) setSession(null);
  const open = !!session?.open;
  const roles = hostStatus ? handoffRoles(hostStatus) : [];
  const roleName = session && session.binding === binding ? session.role : null;
  const selected = roles.find(({ name }) => name === roleName) ?? null;
  const draftKey = hostStatus ? handoffDraftKey(hostStatus, roleName) : "";
  const draft = {
    ...(drafts[draftKey] ?? INITIAL_DRAFT),
    task: session?.attached.includes(draftKey) ? session.task : null,
  };

  function updateDraft(key: string, patch: Partial<DraftFields>) {
    setDrafts((previous) => {
      const current = previous[key] ?? INITIAL_DRAFT;
      const revision = patch.message !== undefined ? current.revision + 1 : current.revision;
      return { ...previous, [key]: { ...current, ...patch, revision } };
    });
  }

  function clearSubmittedDraft(key: string, revision: number) {
    setDrafts((previous) => {
      const current = previous[key];
      if (!current || current.revision !== revision) return previous;
      return { ...previous, [key]: { ...current, message: "", revision: revision + 1 } };
    });
  }

  function finishVerification(request: number, fresh: HostStatus | null) {
    setSession((previous) => {
      if (!previous?.open || previous.request !== request) return previous;
      if (!fresh) return { ...previous, verification: "failed" };
      const verifiedBinding = handoffDraftKey(fresh, null);
      if (previous.binding && previous.binding !== verifiedBinding) return { ...previous, verification: "changed" };
      return { ...previous, binding: verifiedBinding, verification: "ready", verifiedStatus: fresh };
    });
  }

  const verified = !!(hostStatus && open && session.verification === "ready" && session.binding === binding && !session.unboundTask);
  const inspectRole = verified && (roleName === null || !!selected);
  const chat = useNativeChat(supported ? desktopBinding : null, vault, inspectRole ? roleName : undefined);
  useEffect(() => {
    if (chat && inspectRole) void chat.inspect(roleName);
  }, [chat, inspectRole, roleName, session?.request]);

  return (
    <HandoffContext.Provider value={{ label: showChat ? "Chat" : "Prepare handoff", open: (entry) => {
      const request = ++nextRequest.current;
      const role = entry?.role ?? roleName;
      const task = entry?.task && hostStatus ? taskExcerpt(entry.task) : null;
      const attached = task && hostStatus ? [handoffDraftKey(hostStatus, role)] : [];
      if (attached.length) updateDraft(attached[0], { mode: "Ask" });
      setSession({
        request, binding, role, task, attached, open: true, statusAtOpen: status,
        verification: refresh ? "pending" : "ready",
        unboundTask: !!entry?.task && !hostStatus,
      });
      if (refresh) void refresh().then(
        (fresh) => finishVerification(request, fresh),
        () => finishVerification(request, null),
      );
    } }}>
      {children}
      <Sheet open={open} onOpenChange={(next) => {
        if (!next) setSession((previous) => previous && { ...previous, open: false });
      }}>
        <SheetContent
          data-handoff-composer=""
          data-native-chat={chat ? "" : undefined}
          className={cn("flint-sheet gap-0 border-0 data-[side=right]:w-full",
            showChat ? "data-[side=right]:sm:max-w-[520px]" : "data-[side=right]:sm:max-w-[440px]")}
          initialFocus={() => messageRef.current ?? true}
        >
          <SheetHeader className="shrink-0 flex-row items-start gap-3 border-b border-border px-5 py-4 pr-12">
            <span className="mt-0.5 grid size-8 shrink-0 place-items-center rounded-lg border border-border bg-background">
              <MessageSquareIcon aria-hidden="true" className="size-4 text-muted-foreground" />
            </span>
            <div className="min-w-0">
              <SheetTitle>{showChat ? "Chat" : "Prepare handoff"}</SheetTitle>
              <SheetDescription className="mt-0.5 text-xs">{showChat ? "Talk to a linked agent beside your workspace." : "Draft a message to paste into an agent session."}</SheetDescription>
            </div>
          </SheetHeader>
          {hostStatus && verified && (!showChat || chat) ? (
            <DraftEditor
              status={hostStatus}
              chat={chat}
              onSubmitted={() => clearSubmittedDraft(draftKey, draft.revision)}
              roles={roles}
              role={selected}
              roleName={roleName}
              onRoleChange={(value) => {
                const name = roles.find((item) => JSON.stringify(item.name) === value)?.name ?? null;
                setSession((previous) => previous && { ...previous, role: name });
              }}
              draft={draft}
              availableTask={session?.task ?? null}
              update={(patch) => updateDraft(draftKey, patch)}
              onAttach={(attach) => setSession((previous) => previous && {
                ...previous,
                attached: attach ? [...previous.attached, draftKey] : previous.attached.filter((key) => key !== draftKey),
              })}
              messageRef={messageRef}
            />
          ) : open ? (
            <p className="p-5 text-sm text-muted-foreground" role="status">
              {session.verification === "pending" || loading ? "Reading the workspace…"
                : session.verification === "changed" ? (showChat
                  ? "The workspace changed. Close and reopen chat from the current workspace."
                  : "The workspace changed. Close and reopen the handoff from the current workspace.")
                  : session.unboundTask && hostStatus ? "The workspace is ready. Reopen Ask about task to include its excerpt."
                    : verified && showChat ? "Checking native chat availability…"
                      : showChat ? "The workspace is unavailable. Reconnect to open chat."
                        : "The workspace is unavailable. Reconnect to prepare a handoff."}
            </p>
          ) : null}
        </SheetContent>
      </Sheet>
    </HandoffContext.Provider>
  );
}

function DraftEditor({
  status, roles, role, roleName, onRoleChange, draft, availableTask, update, onAttach, messageRef, chat, onSubmitted,
}: {
  status: HostStatus;
  roles: AgentRole[];
  role: AgentRole | null;
  roleName: string | null;
  onRoleChange: (value: string) => void;
  draft: HandoffDraft;
  availableTask: TaskExcerpt | null;
  update: (patch: Partial<DraftFields>) => void;
  onAttach: (attach: boolean) => void;
  messageRef: RefObject<HTMLTextAreaElement | null>;
  chat: ReturnType<typeof useNativeChat>;
  onSubmitted: () => void;
}) {
  const messageId = useId();
  const skillsId = useId();
  const [feedback, setFeedback] = useState<{ payload: string; message: string } | null>(null);
  const unavailable = roleName !== null && !role;
  const payload = unavailable ? null : handoffText(status, role, draft);
  const enabled = payload !== null && !!draft.message.trim();
  const environment = role && status.agents_dir ? roleEnvironment(status.agents_dir, role.name) : null;
  useLayoutEffect(() => {
    if (document.activeElement?.closest("[data-handoff-composer]")) messageRef.current?.focus({ preventScroll: true });
  }, [messageRef]);

  async function copy() {
    if (payload === null) return;
    try {
      await navigator.clipboard.writeText(payload);
      setFeedback({ payload, message: "Copied to clipboard." });
    } catch {
      setFeedback({ payload, message: "Couldn’t copy. Select the preview text to copy it manually." });
    }
  }

  function focusMessage() {
    messageRef.current?.focus({ preventScroll: true });
  }

  function send() {
    if (!chat || unavailable || !canSend(chat.thread(roleName))) return;
    if (!draft.message.trim()) return;
    focusMessage();
    void chat.ask(roleName, nativePrompt(role, draft), draft.message, onSubmitted);
  }

  const controls = (
    <>
      <Select value={JSON.stringify(roleName)} onValueChange={onRoleChange}>
        <SelectTrigger aria-label="Recipient" className="max-w-full">
          <SelectValue className="min-w-0 truncate" />
        </SelectTrigger>
        <SelectContent align="start" alignItemWithTrigger={false}>
          <SelectItem value={ASSISTANT_OPTION}>{ASSISTANT}</SelectItem>
          {roles.map((item) => <SelectItem key={item.name} value={JSON.stringify(item.name)}>{roleLabel(item)}</SelectItem>)}
          {unavailable && <SelectItem value={JSON.stringify(roleName)} disabled>{roleName} (unavailable)</SelectItem>}
        </SelectContent>
      </Select>
      <ToggleGroup variant="outline" size="sm" spacing={0} aria-label={chat ? "Chat mode" : "Handoff mode"} value={draft.mode}
        onValueChange={(value) => {
          const mode = MODES.find((item) => item === value);
          if (mode) update({ mode });
        }}>
        {MODES.map((mode) => <ToggleGroupItem key={mode} value={mode}>{mode}</ToggleGroupItem>)}
      </ToggleGroup>
    </>
  );
  const skills = role && role.skills.length > 0 && (
    <details className="rounded-lg border border-border">
      <summary className="cursor-pointer rounded-lg px-3 py-2 text-xs font-medium">
        Skill references <span className="pl-1 font-normal text-muted-foreground">· {role.skills.filter((path) => draft.skills.includes(path)).length} selected</span>
      </summary>
      <div className="space-y-2 border-t border-border px-3 py-3">
        {role.skills.map((path, index) => (
          <div key={path} className="flex items-start gap-2">
            <Checkbox
              id={`${skillsId}-${index}`}
              checked={draft.skills.includes(path)}
              onCheckedChange={(checked) => update({ skills: checked ? [...draft.skills, path] : draft.skills.filter((item) => item !== path) })}
            />
            <label htmlFor={`${skillsId}-${index}`} className="min-w-0 cursor-pointer break-all font-mono text-xs">{path}</label>
          </div>
        ))}
      </div>
    </details>
  );
  const composer = (
    <div className="overflow-hidden rounded-xl border border-input bg-background focus-within:border-ring">
      <label htmlFor={messageId} className="block px-3 pt-3 text-xs font-medium">Message</label>
      <Textarea
        id={messageId}
        ref={messageRef}
        className={cn("resize-y rounded-none border-0 bg-transparent px-3 pt-2 shadow-none focus-visible:ring-0 dark:bg-transparent",
          chat ? "max-h-36 min-h-16" : "min-h-28")}
        placeholder={draft.mode === "Review" ? "What should the agent review?" : draft.mode === "Research" ? "What should the agent research?" : "What would you like to ask?"}
        value={draft.message}
        onChange={(event) => update({ message: event.target.value })}
        onKeyDown={(event) => {
          if (chat && event.key === "Enter" && (isMac ? event.metaKey : event.ctrlKey) && !event.nativeEvent.isComposing) {
            event.preventDefault();
            send();
          }
        }}
      />
      {draft.task && (
        <div className="flex items-center gap-2 border-t border-border px-3 py-2">
          <FileTextIcon aria-hidden="true" className="size-4 shrink-0 text-muted-foreground" />
          <div className="min-w-0 flex-1">
            <div className="truncate text-xs font-medium">{draft.task.title}</div>
            <div className="text-xs text-muted-foreground">Task excerpt</div>
          </div>
          <Button variant="ghost" size="icon-sm" aria-label="Remove task context" onClick={() => {
            onAttach(false);
            messageRef.current?.focus();
          }}>
            <XIcon />
          </Button>
        </div>
      )}
      {!draft.task && availableTask && (
        <div className="border-t border-border px-2 py-1">
          <Button variant="ghost" size="sm" onClick={() => {
            onAttach(true);
            messageRef.current?.focus();
          }}>
            <PlusIcon /> Add task context
          </Button>
        </div>
      )}
    </div>
  );
  const preview = payload !== null && (
    <details className="rounded-lg border border-border">
      <summary className="cursor-pointer rounded-lg px-3 py-2 text-xs font-medium">Clipboard preview</summary>
      <pre aria-label="Clipboard preview" className="border-t border-border px-3 py-3 font-mono text-xs leading-relaxed wrap-anywhere whitespace-pre-wrap">{payload}</pre>
    </details>
  );
  const copyAction = (
    <Button size="sm" variant={chat ? "outline" : "default"} disabled={!enabled} onClick={() => void copy()}>
      <CopyIcon /> Copy handoff
    </Button>
  );
  const copyFeedback = <span className="text-xs text-muted-foreground" role="status">{feedback?.payload === payload ? feedback.message : ""}</span>;

  if (chat) {
    return <NativeChat
      store={chat}
      role={roleName}
      recipient={unavailable ? roleName : roleLabel(role)}
      unavailable={unavailable}
      controls={controls}
      ready={enabled}
      onSend={send}
      focusMessage={focusMessage}
      composer={
        <div className="-m-1 max-h-[45dvh] space-y-2 overflow-y-auto overscroll-contain p-1">
          {skills}
          <details className="rounded-lg border border-border">
            <summary className="cursor-pointer rounded-lg px-3 py-2 text-xs font-medium">Message preview and adapter access</summary>
            <div className="space-y-2 border-t border-border px-3 py-2 text-xs leading-relaxed text-muted-foreground">
              <p>Shards sends your message, the preset instructions, any attached task excerpt and the selected skill paths. For a selected role, Shards also sends instructions from its AGENTS.md or CLAUDE.md at the start. Follow-ups share the conversation until the session ends or sits idle for five minutes.</p>
              <p>Shards starts the executable with a fresh home and supplies no MCP, shell or file tools. The adapter runs as your OS user and may have its own tools, file access or network access.</p>
              <p>Working directory {environment ? <code className="wrap-anywhere">{environment}</code> : "private Assistant home"}</p>
              {!unavailable && <pre aria-label="Message preview" className="max-h-28 overflow-auto rounded-md bg-muted/40 p-2 font-mono wrap-anywhere whitespace-pre-wrap text-foreground">{nativePrompt(role, draft)}</pre>}
            </div>
          </details>
          {composer}
          {!chat.thread(roleName).snapshot?.linkId && <details className="rounded-lg border border-border">
            <summary className="cursor-pointer rounded-lg px-3 py-2 text-xs font-medium">Use an existing session</summary>
            <div className="space-y-2 border-t border-border px-3 py-2">
              {preview}
              <div className="flex items-center justify-between gap-2">{copyFeedback}{copyAction}</div>
            </div>
          </details>}
        </div>
      }
    />;
  }

  return (
    <>
      <div className="min-h-0 flex-1 space-y-5 overflow-y-auto overscroll-contain px-5 py-5">
        <div className="flex flex-wrap items-center justify-between gap-2">
          {controls}
        </div>
        {unavailable && <p className="text-sm text-muted-foreground" role="status">This role is unavailable. Choose a recipient to prepare a handoff.</p>}

        <dl className="grid gap-1 text-xs">
          <div className="grid grid-cols-[7rem_minmax(0,1fr)] items-baseline gap-2">
            <dt className="text-muted-foreground">Workspace</dt>
            <dd className="break-all font-mono">{status.vault}</dd>
          </div>
          {environment && <div className="grid grid-cols-[7rem_minmax(0,1fr)] items-baseline gap-2">
            <dt className="text-muted-foreground">Agent environment</dt>
            <dd className="break-all font-mono">{environment}</dd>
          </div>}
        </dl>

        {skills}
        {composer}
        {preview}
      </div>
      <div className="flex shrink-0 items-center justify-between gap-3 border-t border-border px-5 py-3">
        {copyFeedback}
        {copyAction}
      </div>
    </>
  );
}
