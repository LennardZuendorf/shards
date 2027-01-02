import { CopyIcon, FileTextIcon, MessageSquareIcon, PlusIcon, XIcon } from "lucide-react";
import { useId, useLayoutEffect, useRef, useState, type ReactNode, type RefObject } from "react";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Sheet, SheetContent, SheetDescription, SheetHeader, SheetTitle } from "@/components/ui/sheet";
import { Textarea } from "@/components/ui/textarea";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import type { AgentRole, HostStatus } from "@/lib/types";
import { HandoffContext } from "./handoff-context";
import { ASSISTANT, EMPTY_DRAFT, MODES, handoffDraftKey, handoffRoles, handoffText, roleEnvironment, roleLabel, taskExcerpt, type HandoffDraft, type TaskExcerpt } from "./handoff-draft";

const ASSISTANT_OPTION = JSON.stringify(null);
type SavedDraft = Omit<HandoffDraft, "task">;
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

  // Close the sheet on a rebind before it can expose or attach data under the new authority.
  if (session?.open && session.verification === "ready" && session.binding && session.binding !== binding) setSession(null);
  const open = !!session?.open;
  const roles = hostStatus ? handoffRoles(hostStatus) : [];
  const roleName = session?.binding === binding ? session.role : null;
  const selected = roles.find(({ name }) => name === roleName) ?? null;
  const draftKey = hostStatus ? handoffDraftKey(hostStatus, roleName) : "";
  const draft = {
    ...(drafts[draftKey] ?? EMPTY_DRAFT),
    task: session?.attached.includes(draftKey) ? session.task : null,
  };

  function updateDraft(key: string, patch: Partial<SavedDraft>) {
    setDrafts((previous) => ({
      ...previous,
      [key]: { ...(previous[key] ?? EMPTY_DRAFT), ...patch },
    }));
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

  return (
    <HandoffContext.Provider value={(entry) => {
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
    }}>
      {children}
      <Sheet open={open} onOpenChange={(next) => {
        if (!next) setSession((previous) => previous && { ...previous, open: false });
      }}>
        <SheetContent
          data-handoff-composer=""
          className="flint-sheet gap-0 border-0 data-[side=right]:w-full data-[side=right]:sm:max-w-[440px]"
          initialFocus={() => messageRef.current ?? true}
        >
          <SheetHeader className="shrink-0 flex-row items-start gap-3 border-b border-border px-5 py-4 pr-12">
            <span className="mt-0.5 grid size-8 shrink-0 place-items-center rounded-lg border border-border bg-background">
              <MessageSquareIcon aria-hidden="true" className="size-4 text-muted-foreground" />
            </span>
            <div className="min-w-0">
              <SheetTitle>Prepare handoff</SheetTitle>
              <SheetDescription className="mt-0.5 text-xs">Draft a message to paste into an agent session.</SheetDescription>
            </div>
          </SheetHeader>
          {hostStatus && open && session.verification === "ready" && session.binding === binding && !session.unboundTask ? (
            <DraftEditor
              status={hostStatus}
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
                : session.verification === "changed" ? "The workspace changed. Close and reopen the handoff from the current workspace."
                  : session.unboundTask && hostStatus ? "The workspace is ready. Reopen Ask about task to include its excerpt."
                    : "The workspace is unavailable. Reconnect to prepare a handoff."}
            </p>
          ) : null}
        </SheetContent>
      </Sheet>
    </HandoffContext.Provider>
  );
}

function DraftEditor({
  status, roles, role, roleName, onRoleChange, draft, availableTask, update, onAttach, messageRef,
}: {
  status: HostStatus;
  roles: AgentRole[];
  role: AgentRole | null;
  roleName: string | null;
  onRoleChange: (value: string) => void;
  draft: HandoffDraft;
  availableTask: TaskExcerpt | null;
  update: (patch: Partial<SavedDraft>) => void;
  onAttach: (attach: boolean) => void;
  messageRef: RefObject<HTMLTextAreaElement | null>;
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

  return (
    <>
      <div className="min-h-0 flex-1 space-y-5 overflow-y-auto overscroll-contain px-5 py-5">
        <div className="flex flex-wrap items-center justify-between gap-2">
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
          <ToggleGroup variant="outline" size="sm" spacing={0} aria-label="Handoff mode" value={draft.mode}
            onValueChange={(value) => {
              const mode = MODES.find((item) => item === value);
              if (mode) update({ mode });
            }}>
            {MODES.map((mode) => <ToggleGroupItem key={mode} value={mode}>{mode}</ToggleGroupItem>)}
          </ToggleGroup>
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

        {role && role.skills.length > 0 && (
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
        )}

        <div className="overflow-hidden rounded-xl border border-input bg-background focus-within:border-ring">
          <label htmlFor={messageId} className="block px-3 pt-3 text-xs font-medium">Message</label>
          <Textarea
            id={messageId}
            ref={messageRef}
            className="min-h-28 resize-y rounded-none border-0 bg-transparent px-3 pt-2 shadow-none focus-visible:ring-0 dark:bg-transparent"
            placeholder={draft.mode === "Review" ? "What should the agent review?" : draft.mode === "Research" ? "What should the agent research?" : "What would you like to ask?"}
            value={draft.message}
            onChange={(event) => update({ message: event.target.value })}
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

        {payload !== null && <details className="rounded-lg border border-border">
          <summary className="cursor-pointer rounded-lg px-3 py-2 text-xs font-medium">Clipboard preview</summary>
          <pre aria-label="Clipboard preview" className="border-t border-border px-3 py-3 font-mono text-xs leading-relaxed wrap-anywhere whitespace-pre-wrap">{payload}</pre>
        </details>}
      </div>
      <div className="flex shrink-0 items-center justify-between gap-3 border-t border-border px-5 py-3">
        <span className="text-xs text-muted-foreground" role="status">{feedback?.payload === payload ? feedback.message : ""}</span>
        <Button size="sm" disabled={!enabled} onClick={() => void copy()}>
          <CopyIcon /> Copy handoff
        </Button>
      </div>
    </>
  );
}
