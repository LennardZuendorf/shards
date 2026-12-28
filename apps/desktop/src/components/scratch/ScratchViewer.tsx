import { ScrollPane } from "@/components/shared/ScrollPane";
/**
 * One scratchpad: rendered/raw body that live-updates while the agent writes, an interactive
 * checklist, full edit (with a conflict check), append box and clear with undo.
 */
import { isNotFound } from "@/lib/errors";
import { ReadError } from "@/components/shared/ReadError";
import { AlertTriangleIcon, CodeIcon, CopyIcon, EyeIcon, MoreHorizontalIcon, PencilIcon, SendIcon, Trash2Icon, XIcon } from "lucide-react";
import { ShardsGlyph } from "@/components/shared/ShardsIcon";
import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { toast } from "sonner";
import { copied } from "@/lib/copy";
import { Banner, LiveDot, RelTime, useNow } from "@/components/agent/primitives";
import { MemoryDialog } from "@/components/memory/MemoryDialog";
import { Markdown } from "@/components/note/Markdown";
import { MemberAvatar } from "@/components/shared/Avatar";
import { EmptyState } from "@/components/shared/EmptyState";
import { Kbd } from "@/components/shared/Kbd";
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from "@/components/ui/alert-dialog";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuSeparator, DropdownMenuTrigger } from "@/components/ui/dropdown-menu";
import { Skeleton } from "@/components/ui/skeleton";
import { Textarea } from "@/components/ui/textarea";
import { DETAIL_MODAL, useHotkey } from "@/lib/hotkeys";
import { useMemberMap } from "@/lib/hooks";
import type { Scratch } from "@/lib/types";
import { cn } from "@/lib/utils";
import { ScratchConflict, useAppendScratch, useClearScratch, useScratch, useSetScratch } from "./hooks";
import { byteLength, formatBytes, liveness, parseChecklist, toggleChecklistLine } from "./scratch-utils";
import { useDetailDraftState } from "@/app/detail-draft-state";
import { clearUnsaved, setUnsaved, useUnsaved } from "@/lib/unsaved";

export function ScratchViewer({ agent, name, onClose }: { agent: string; name: string; onClose: () => void }) {
  const q = useScratch(agent, name);
  const s = q.data;
  const now = useNow(15_000);
  const members = useMemberMap();
  const setScratch = useSetScratch();
  const append = useAppendScratch();
  const clear = useClearScratch({ onDone: onClose });
  const [raw, setRaw] = useDetailDraftState("scratch-raw", false);
  const [editing, setEditing] = useDetailDraftState<{ draft: string; base: string | null } | null>("scratch-editing", null);
  const [conflict, setConflict] = useDetailDraftState<Scratch | null>("scratch-conflict", null);
  const [note, setNote] = useDetailDraftState("scratch-note", "");
  const [saving, setSaving] = useDetailDraftState("scratch-saving", false);
  const [appending, setAppending] = useDetailDraftState("scratch-appending", false);
  const [stamp, setStamp] = useDetailDraftState("scratch-stamp", true);
  const [promote, setPromote] = useState(false);
  const [flash, setFlash] = useState(false);
  const lastUpdated = useRef<string | null | undefined>(undefined);
  const selfWrite = useRef(false);

  // Flash when the file changes underneath us (agent writes arrive via vault events).
  useEffect(() => {
    const u = s?.updated;
    if (lastUpdated.current !== undefined && u && u !== lastUpdated.current && !selfWrite.current) {
      setFlash(true);
      const t = setTimeout(() => setFlash(false), 2400);
      lastUpdated.current = u;
      return () => clearTimeout(t);
    }
    selfWrite.current = false;
    lastUpdated.current = u;
  }, [s?.updated]);

  useHotkey("e", () => s && setEditing({ draft: s.body ?? "", base: s.updated }), { description: "Edit scratchpad", group: "Scratchpads", enabled: !!s && !editing, modal: DETAIL_MODAL });
  useHotkey("v", () => setRaw((r) => !r), { description: "Toggle raw / rendered", group: "Scratchpads", enabled: !!s && !editing, modal: DETAIL_MODAL });
  useHotkey("a", () => document.getElementById("scratch-append")?.focus(), { description: "Leave a note for the agent", group: "Scratchpads", enabled: !!s && !editing, modal: DETAIL_MODAL });

  const bodyKey = `scratch:${agent}/${name}:body`;
  const noteKey = `scratch:${agent}/${name}:note`;
  useUnsaved(bodyKey, editing !== null && editing.draft !== s?.body, { retained: true });
  useUnsaved(noteKey, note.trim() !== "", { retained: true });

  const scratchBody = s?.body;
  const prefill = useMemo(
    () => (promote ? { title: name.replace(/[-_]+/g, " "), body: scratchBody ?? "", source: `scratch:${agent}/${name}`, owner: agent } : null),
    // Snapshot when the dialog opens; live writes must not reset the form.
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [promote, agent, name],
  );

  const failed = q.error && !q.data && !isNotFound(q.error);
  const missing = !s && !q.isLoading && !failed;
  useEffect(() => {
    if (missing) clearUnsaved(`scratch:${agent}/${name}:`);
  }, [missing, agent, name]);
  if (!s) {
    return (
      <div className="flex h-full flex-col">
        <Bar onClose={onClose}>
          <span className="font-mono text-xs text-muted-foreground">
            {agent}/{name}
          </span>
        </Bar>
        {q.isLoading ? (
          <div className="space-y-3 p-5">
            <Skeleton className="h-5 w-1/2" />
            <Skeleton className="h-40 w-full" />
          </div>
        ) : failed ? (
          <ReadError compact error={q.error} what="scratchpads" onRetry={() => void q.refetch()} />
        ) : (
          <EmptyState compact icon={ShardsGlyph.note} tone="muted" title="Scratchpad not found" description="The agent may have cleared it." />
        )}
      </div>
    );
  }

  const body = s.body ?? "";
  const live = liveness(s.updated, now);
  const check = parseChecklist(body);
  const who = members.get(agent)?.name ?? agent;

  const save = async (draft: string, base: string | null | undefined) => {
    if (saving) return;
    const submitted = editing;
    setSaving(true);
    selfWrite.current = true;
    try {
      await setScratch.mutateAsync({ agent, name, body: draft, expectUpdated: base });
      setEditing(current => {
        if (current !== submitted) return current;
        setUnsaved(bodyKey, false);
        return null;
      });
      toast.success("Scratchpad saved");
    } catch (e) {
      selfWrite.current = false;
      if (e instanceof ScratchConflict) setConflict(e.latest);
    } finally {
      setSaving(false);
    }
  };

  const toggle = (line: number) => {
    const next = toggleChecklistLine(body, line);
    if (next === body) return;
    selfWrite.current = true;
    setScratch.mutate(
      { agent, name, body: next, expectUpdated: s.updated },
      {
        onError: (e) => {
          selfWrite.current = false;
          if (e instanceof ScratchConflict) toast.warning(`${who} just wrote to this file — reloaded, try again.`);
        },
      },
    );
  };

  const sendNote = async () => {
    if (!note.trim() || appending) return;
    setAppending(true);
    selfWrite.current = true;
    try {
      await append.mutateAsync({ agent, name, text: note, timestamp: stamp });
      setNote(current => {
        if (current !== note) return current;
        setUnsaved(noteKey, false);
        return "";
      });
    } catch {
      // The mutation hook reports errors and retains the note.
    } finally {
      setAppending(false);
    }
  };

  return (
    <div className="flex h-full min-h-0 flex-col">
      <Bar onClose={onClose}>
        {/* The title keeps its full width; the controls take a second line when they do not fit. */}
        <div className="mr-auto flex min-w-0 items-center gap-2">
          <MemberAvatar id={agent} size="sm" />
          <div data-testid="scratch-title" title={`${who} / ${name}`} className="min-w-0 truncate text-[13px]">
            <span className="text-muted-foreground">{who} /</span> <span className="font-mono font-medium">{name}</span>
          </div>
        </div>
        {live === "live" && (
          <span className="inline-flex items-center gap-1.5 rounded-full bg-status-working/10 px-2 py-0.5 text-xs font-medium text-status-working">
            <LiveDot /> Live
          </span>
        )}
        <div className="ml-auto flex items-center gap-0.5">
          {!editing && (
            <>
              <div className="mr-1 inline-flex h-7 rounded-lg bg-muted p-0.5" role="radiogroup" aria-label="View mode">
                <button type="button" role="radio" aria-checked={!raw} onClick={() => setRaw(false)} className={cn("inline-flex items-center gap-1 rounded-md px-2 text-xs", !raw ? "bg-background ring-1 ring-border" : "text-muted-foreground")}>
                  <EyeIcon className="size-3" /> Rendered
                </button>
                <button type="button" role="radio" aria-checked={raw} onClick={() => setRaw(true)} className={cn("inline-flex items-center gap-1 rounded-md px-2 text-xs", raw ? "bg-background ring-1 ring-border" : "text-muted-foreground")}>
                  <CodeIcon className="size-3" /> Raw
                </button>
              </div>
              <Button variant="ghost" size="icon-sm" aria-label="Edit (E)" title="Edit (E)" onClick={() => setEditing({ draft: body, base: s.updated })}>
                <PencilIcon />
              </Button>
            </>
          )}
          <DropdownMenu>
            <DropdownMenuTrigger asChild>
              <Button variant="ghost" size="icon-sm" aria-label="More actions">
                <MoreHorizontalIcon />
              </Button>
            </DropdownMenuTrigger>
            <DropdownMenuContent align="end" className="w-56">
              <DropdownMenuItem onSelect={() => setPromote(true)}>
                <ShardsGlyph.memory /> Promote to memory…
              </DropdownMenuItem>
              <DropdownMenuItem onSelect={() => void navigator.clipboard?.writeText(body).then(() => toast.success(copied("body")))}>
                <CopyIcon /> Copy body
              </DropdownMenuItem>
              {s.path && (
                <DropdownMenuItem onSelect={() => void navigator.clipboard?.writeText(s.path ?? "").then(() => toast.success(copied("path")))}>
                  <ShardsGlyph.note /> Copy file path
                </DropdownMenuItem>
              )}
              <DropdownMenuSeparator />
              <DropdownMenuItem variant="destructive" onSelect={() => clear.mutate({ agent, name })}>
                <Trash2Icon /> Clear scratchpad
              </DropdownMenuItem>
            </DropdownMenuContent>
          </DropdownMenu>
        </div>
      </Bar>

      <div className="flex shrink-0 flex-wrap items-center gap-x-3 gap-y-1 border-b px-4 py-2 font-mono text-xs text-muted-foreground">
        <span>
          Updated <RelTime iso={s.updated} now={now} />
        </span>
        <span>
          Created <RelTime iso={s.created} now={now} />
        </span>
        <span className="tabular-nums">{formatBytes(byteLength(body))}</span>
        {check.total > 0 && (
          <span className="inline-flex items-center gap-1.5 tabular-nums">
            <span className="h-1 w-16 overflow-hidden rounded-full bg-muted">
              <span className="block h-full rounded-full bg-status-done" style={{ width: `${(check.done / check.total) * 100}%` }} />
            </span>
            {check.done}/{check.total} done
          </span>
        )}
      </div>

      <ScrollPane label="Scratchpad content" detail>
        <div className="px-5 py-4">
          {editing ? (
            <div className="space-y-2">
              <Banner tone={live === "live" || live === "active" ? "warning" : "muted"} icon={AlertTriangleIcon}>
                {live === "live" || live === "active" ? (
                  <>
                    <b>{who}</b> {live === "live" ? "is writing this file right now" : "wrote to this file in the last 30 minutes"}. Saving replaces the whole body; if the agent writes first you’ll be asked before overwriting.
                  </>
                ) : (
                  <>Saving replaces the whole body. {who} may write to it at any time — prefer “Leave a note” for instructions.</>
                )}
              </Banner>
              <Textarea
                autoFocus
                aria-label="Scratchpad body"
                data-detail-field="scratch-body"
                value={editing.draft}
                onChange={(e) => setEditing({ ...editing, draft: e.target.value })}
                onKeyDown={(e) => {
                  if ((e.metaKey || e.ctrlKey) && e.key === "Enter") save(editing.draft, editing.base);
                  if (e.key === "Escape") {
                    e.stopPropagation();
                    setEditing(null);
                  }
                }}
                className="min-h-80 font-mono text-[13px] leading-relaxed"
              />
              <div className="flex items-center gap-2">
                <span className="text-xs text-muted-foreground">
                  <Kbd keys="mod+enter" /> save · <Kbd keys="escape" /> cancel
                </span>
                <div className="ml-auto flex gap-1.5">
                  <Button variant="ghost" size="sm" onClick={() => setEditing(null)}>
                    Cancel
                  </Button>
                  <Button size="sm" onClick={() => save(editing.draft, editing.base)} disabled={saving}>
                    Save
                  </Button>
                </div>
              </div>
            </div>
          ) : (
            <div className={cn("-m-2 rounded-xl p-2 transition-shadow duration-700", flash && "shadow-[0_0_0_2px_var(--status-working)]")}>
              {flash && (
                <div className="mb-2 inline-flex items-center gap-1.5 rounded-full bg-status-working/10 px-2 py-0.5 text-xs font-medium text-status-working">
                  <LiveDot /> {who} just updated this
                </div>
              )}
              {!body.trim() ? (
                <p className="text-sm text-muted-foreground italic">Empty scratchpad.</p>
              ) : raw ? (
                <pre className="overflow-x-auto rounded-lg border bg-muted/40 p-3 font-mono text-[12.5px] leading-relaxed whitespace-pre-wrap">{body}</pre>
              ) : (
                <Markdown onToggleTask={toggle}>{body}</Markdown>
              )}
            </div>
          )}
        </div>
      </ScrollPane>

      {!editing && (
        <div className="shrink-0 border-t bg-muted/20 p-3">
          <div className="rounded-2xl border border-border/70 bg-card ring-1 ring-border focus-within:border-ring focus-within:ring-2 focus-within:ring-ring">
            <textarea
              id="scratch-append"
              aria-label="Leave a note"
              data-detail-field="scratch-note"
              value={note}
              onChange={(e) => setNote(e.target.value)}
              onKeyDown={(e) => {
                if ((e.metaKey || e.ctrlKey) && e.key === "Enter") sendNote();
                if (e.key === "Escape") (e.target as HTMLTextAreaElement).blur();
              }}
              rows={2}
              placeholder={`Leave a note for ${who}… (appended to the file)`}
              className="block w-full resize-none bg-transparent px-3 pt-2.5 text-[13px] outline-none placeholder:text-muted-foreground"
            />
            <div className="flex items-center gap-2 px-2 pb-2">
              <label className="inline-flex items-center gap-1.5 text-xs text-muted-foreground">
                <Checkbox checked={stamp} onCheckedChange={(v) => setStamp(v === true)} /> Timestamp &amp; sign
              </label>
              <span className="ml-auto text-xs text-muted-foreground">
                <Kbd keys="mod+enter" />
              </span>
              <Button size="xs" onClick={sendNote} disabled={!note.trim() || appending}>
                <SendIcon /> Append
              </Button>
            </div>
          </div>
        </div>
      )}

      <AlertDialog open={!!conflict} onOpenChange={(o) => !o && setConflict(null)}>
        <AlertDialogContent
          className="data-[size=default]:sm:max-w-lg"
          // Save disables itself, so the dialog has no origin to return to. Body focus would let
          // page hotkeys discard the draft.
          onCloseAutoFocus={(e) => {
            const editor = document.querySelector<HTMLElement>('[data-detail-field="scratch-body"]');
            if (!editor) return;
            e.preventDefault();
            editor.focus({ preventScroll: true });
          }}
        >
          <AlertDialogHeader>
            <AlertDialogTitle>{who} wrote to this file since you started editing</AlertDialogTitle>
            <AlertDialogDescription>
              Their latest version was saved <RelTime iso={conflict?.updated} />. Overwrite replaces it with your draft. Discard & reload drops your draft and shows their changes.
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            {/* Cancel takes the initial focus, so Enter and Escape both keep the draft. */}
            <AlertDialogCancel>Keep editing</AlertDialogCancel>
            <AlertDialogAction variant="outline" onClick={() => setEditing(null)}>
              Discard & reload
            </AlertDialogAction>
            <AlertDialogAction
              onClick={() => {
                if (editing) save(editing.draft, undefined);
              }}
            >
              Overwrite anyway
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>

      <MemoryDialog
        open={promote}
        onOpenChange={setPromote}
        prefill={prefill}
      />
    </div>
  );
}

function Bar({ children, onClose }: { children: ReactNode; onClose: () => void }) {
  return (
    <div className="flex shrink-0 items-start gap-2 border-b px-4">
      <div className="flex min-h-12 min-w-0 flex-1 flex-wrap items-center gap-x-2 gap-y-1 py-2">{children}</div>
      <div className="flex h-12 shrink-0 items-center">
        <Button variant="ghost" size="icon-sm" onClick={onClose} aria-label="Close">
          <XIcon />
        </Button>
      </div>
    </div>
  );
}
