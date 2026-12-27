import { ScrollPane } from "@/components/shared/ScrollPane";
/** Memory detail/editor panel: properties, body editor, supersession chain, forget. */
import { isNotFound } from "@/lib/errors";
import { ReadError } from "@/components/shared/ReadError";
import { bodySha256 } from "@/lib/body-hash";
import { AlertTriangleIcon, ArrowRightIcon, CalendarClockIcon, CircleSlashIcon, ClockIcon, CopyIcon, FileIcon, GaugeIcon, LinkIcon, LockIcon, MoreHorizontalIcon, PencilIcon, ReplaceIcon, ShapesIcon, Trash2Icon, XIcon } from "lucide-react";
import { ShardsGlyph } from "@/components/shared/ShardsIcon";
import { useEffect, useMemo, useState, type ReactNode } from "react";
import { toast } from "sonner";
import { copied } from "@/lib/copy";
import { Banner, PropRow, RelTime, useNow } from "@/components/agent/primitives";
import { isUnknownTool } from "@/components/agent/host-safe";
import { Markdown } from "@/components/note/Markdown";
import { TagEditor } from "@/components/note/TagEditor";
import { MemberAvatar } from "@/components/shared/Avatar";
import { EmptyState } from "@/components/shared/EmptyState";
import { Kbd } from "@/components/shared/Kbd";
import { SourceConflictNotice } from "@/components/shared/SourceConflictNotice";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuShortcut,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Skeleton } from "@/components/ui/skeleton";
import { Textarea } from "@/components/ui/textarea";
import { tagSpec, type MemoryUpdateArgs } from "@/lib/api";
import { selectableProjects } from "@/lib/archive";
import { DETAIL_MODAL, useHotkey } from "@/lib/hotkeys";
import { useMemberMap, useProjects } from "@/lib/hooks";
import { MEMORY_KINDS, type Memory, type MemoryKind } from "@/lib/types";
import { cn } from "@/lib/utils";
import { ExpiryBadge, ImportanceDots, KIND_META, KindIcon, kindMeta } from "./badges";
import { isBodyConflict, useAppendMemory, useForgetMemory, useLatestMemory, useMemory, useSetMemoryBody, useUpdateMemory } from "./hooks";
import { MemoryDialog } from "./MemoryDialog";
import { MemoryLinks } from "./MemoryLinks";
import { expiryState, recallEligibility, supersessionChain } from "./memory-utils";
import { useDetailDraftController, useDetailDraftState } from "@/app/detail-draft-state";
import { clearUnsaved, setUnsaved, useUnsaved } from "@/lib/unsaved";

const NONE = "__none__";

function copy(text: string, what: string) {
  void navigator.clipboard?.writeText(text).then(
    () => toast.success(copied(what)),
    () => toast.error("Clipboard unavailable"),
  );
}

export interface MemoryDetailProps {
  id: string;
  /** Every memory (incl. expired/superseded) for chain + successor lookup. */
  all?: Memory[];
  onClose: () => void;
  onNavigate: (id: string) => void;
  className?: string;
}

export function MemoryDetail({ id, all = [], onClose, onNavigate, className }: MemoryDetailProps) {
  const fromList = all.find((m) => m.id === id);
  const q = useMemory(id);
  // The list row is the freshest for frontmatter (optimistic); the detail fetch adds the body.
  const memory: Memory | undefined = q.data ? { ...q.data, ...(fromList ?? {}), body: q.data.body } : fromList;
  const failed = q.error && !q.data && !isNotFound(q.error);
  const gone = !q.data && isNotFound(q.error);
  // A list row has no body: nothing may read or write the body until the detail read lands.
  const loaded = !!q.data;
  const now = useNow();
  const update = useUpdateMemory();
  const forget = useForgetMemory({ onDone: onClose });
  const [supersedeOpen, setSupersedeOpen] = useState(false);

  useHotkey("e", () => document.getElementById("memory-edit-body")?.click(), { description: "Edit memory body", group: "Memories", enabled: loaded, modal: DETAIL_MODAL });
  useHotkey("shift+s", () => setSupersedeOpen(true), { description: "Supersede memory", group: "Memories", enabled: loaded, modal: DETAIL_MODAL });
  useHotkey("mod+backspace", () => memory && forget.mutate(memory), { description: "Forget memory", group: "Memories", enabled: !!memory && !failed && !gone, allowInInput: false, modal: DETAIL_MODAL });

  const missing = !q.isLoading && !failed && (!memory || gone);
  useEffect(() => {
    if (missing) clearUnsaved(`memory:${id}:`);
  }, [missing, id]);

  if (!memory || failed || gone) {
    return (
      <div className={cn("flex h-full flex-col", className)}>
        <PanelBar onClose={onClose} />
        {q.isLoading ? (
          <div className="space-y-3 p-5">
            <Skeleton className="h-6 w-3/4" />
            <Skeleton className="h-4 w-1/2" />
            <Skeleton className="h-32 w-full" />
          </div>
        ) : failed ? (
          <ReadError compact error={q.error} what="this memory" onRetry={() => void q.refetch()} />
        ) : (
          <EmptyState compact icon={ShardsGlyph.memory} tone="muted" title="Memory not found" description={`${id} may have been forgotten or replaced.`} />
        )}
      </div>
    );
  }

  const set = (args: MemoryUpdateArgs) => update.mutate({ memory, args });
  const elig = recallEligibility(memory, now);
  const successor = memory.superseded_by ? all.find((m) => m.id === memory.superseded_by) : undefined;
  const exp = expiryState(memory.expires, now);

  return (
    <div className={cn("flex h-full min-h-0 flex-col", className)}>
      <PanelBar onClose={onClose}>
        <KindIcon kind={memory.kind} size="sm" />
        <button type="button" className="font-mono text-xs text-muted-foreground hover:text-foreground" onClick={() => copy(memory.id, "id")} title="Copy id">
          {memory.id}
        </button>
        <div className="ml-auto flex items-center gap-1">
          <Button variant="ghost" size="sm" disabled={!loaded} onClick={() => setSupersedeOpen(true)} title="Write a corrected version (⇧S)">
            <ReplaceIcon /> Supersede
          </Button>
          <DropdownMenu>
            <DropdownMenuTrigger asChild>
              <Button variant="ghost" size="icon-sm" aria-label="More actions">
                <MoreHorizontalIcon />
              </Button>
            </DropdownMenuTrigger>
            <DropdownMenuContent align="end" className="w-52">
              <DropdownMenuItem onSelect={() => copy(memory.id, "id")}>
                <CopyIcon /> Copy id
              </DropdownMenuItem>
              <DropdownMenuItem onSelect={() => copy(`[[${memory.id}]]`, "wikilink")}>
                <LinkIcon /> Copy wikilink
              </DropdownMenuItem>
              {memory.path && (
                <DropdownMenuItem onSelect={() => copy(memory.path ?? "", "path")}>
                  <FileIcon /> Copy file path
                </DropdownMenuItem>
              )}
              <DropdownMenuSeparator />
              <DropdownMenuItem variant="destructive" onSelect={() => forget.mutate(memory)}>
                <Trash2Icon /> Forget
                <DropdownMenuShortcut>
                  <Kbd keys="mod+backspace" />
                </DropdownMenuShortcut>
              </DropdownMenuItem>
            </DropdownMenuContent>
          </DropdownMenu>
        </div>
      </PanelBar>

      <ScrollPane label="Memory content" detail>
        <div className="space-y-4 px-5 py-4">
          <EditableTitle unsavedKey={`memory:${memory.id}:title`} value={memory.title} onSave={(title) => set({ title })} struck={!!memory.superseded_by} />

          <div className="flex flex-wrap items-center gap-2">
            {elig.ok ? (
              <span className="inline-flex h-5 items-center gap-1 rounded-full bg-success/10 px-2 text-xs font-medium text-success">
                <ShardsGlyph.done className="size-3" /> Recalled
              </span>
            ) : (
              <span className="inline-flex h-5 items-center gap-1 rounded-full bg-muted px-2 text-xs font-medium text-muted-foreground">
                <CircleSlashIcon className="size-3" /> Not recalled · {elig.reason}
              </span>
            )}
            {memory.scope === "private" && (
              <span className="inline-flex h-5 items-center gap-1 rounded-full px-2 text-xs font-medium text-foreground">
                <LockIcon className="size-3" /> Private to {memory.owner ?? "its author"}
              </span>
            )}
          </div>

          {memory.superseded_by && (
            <Banner
              tone="muted"
              icon={ReplaceIcon}
              action={
                <Button variant="outline" size="xs" onClick={() => memory.superseded_by && onNavigate(memory.superseded_by)}>
                  Open <ArrowRightIcon />
                </Button>
              }
            >
              Replaced by <span className="font-medium text-foreground">{successor?.title ?? memory.superseded_by}</span>
              {successor?.created && (
                <>
                  {" "}
                  · <RelTime iso={successor.created} now={now} />
                </>
              )}
            </Banner>
          )}
          {exp === "expired" && (
            <Banner
              tone="danger"
              icon={AlertTriangleIcon}
              action={
                <>
                  <Button variant="outline" size="xs" onClick={() => set({ expires: "30d" })}>
                    Extend 30d
                  </Button>
                  <Button variant="outline" size="xs" onClick={() => set({ expires: "none" })}>
                    Never expire
                  </Button>
                </>
              }
            >
              Expired <RelTime iso={memory.expires} now={now} />. Hidden from the default list and from recall.
            </Banner>
          )}

          <div className="space-y-0.5 rounded-2xl border border-border/70 bg-muted/30 px-3 py-2.5">
            <PropRow label="Kind" icon={ShapesIcon}>
              <Select value={memory.kind} onValueChange={(v) => set({ kind: v as MemoryKind })}>
                <SelectTrigger aria-label="Kind" size="sm" className="h-7 w-full max-w-48 border-transparent bg-transparent px-1.5 shadow-none hover:bg-muted dark:bg-transparent">
                  <SelectValue>
                    <span className={cn("inline-flex items-center gap-1.5", kindMeta(memory.kind).text)}>
                      {(() => {
                        const M = kindMeta(memory.kind);
                        return <M.icon className="size-3.5" />;
                      })()}
                      {kindMeta(memory.kind).label}
                    </span>
                  </SelectValue>
                </SelectTrigger>
                <SelectContent>
                  {MEMORY_KINDS.map((k) => {
                    const M = KIND_META[k];
                    return (
                      <SelectItem key={k} value={k}>
                        <M.icon className={M.text} /> {M.label}
                      </SelectItem>
                    );
                  })}
                </SelectContent>
              </Select>
            </PropRow>
            <PropRow label="Importance" icon={GaugeIcon}>
              <div className="flex items-center gap-2 px-1">
                <ImportanceDots value={memory.importance} onChange={(importance) => set({ importance })} size="md" />
                <span className="text-xs text-muted-foreground tabular-nums">{memory.importance ?? "3 (default)"}</span>
              </div>
            </PropRow>
            <PropRow label="Visibility" icon={LockIcon}>
              <div className="inline-flex h-7 rounded-lg bg-muted p-0.5">
                {(["shared", "private"] as const).map((s) => (
                  <button
                    key={s}
                    type="button"
                    onClick={() => memory.scope !== s && set({ scope: s })}
                    className={cn("rounded-md px-2.5 text-xs font-medium capitalize", memory.scope === s ? "bg-background text-foreground ring-1 ring-border" : "text-muted-foreground hover:text-foreground")}
                  >
                    {s}
                  </button>
                ))}
              </div>
            </PropRow>
            <PropRow label="Author" icon={ShardsGlyph.human}>
              <OwnerValue owner={memory.owner} />
            </PropRow>
            <PropRow label="Project" icon={ShardsGlyph.project}>
              <ProjectSelect value={memory.project} onChange={(project) => set({ project })} />
            </PropRow>
            <PropRow label="Expires" icon={CalendarClockIcon}>
              <ExpiryEditor memory={memory} now={now} onSet={(expires) => set({ expires })} />
            </PropRow>
            <PropRow label="Source" icon={LinkIcon}>
              <InlineInput unsavedKey={`memory:${memory.id}:field:Where this came from`} value={memory.source ?? ""} placeholder="Where this came from" onSave={(v) => v.trim() && v !== memory.source && set({ source: v.trim() })} />
            </PropRow>
            <PropRow label="Tags" icon={ShardsGlyph.label}>
              <TagEditor
                value={memory.tags}
                onChange={(next) => {
                  const spec = tagSpec.diff(memory.tags, next);
                  if (spec) set({ tags: spec });
                }}
              />
            </PropRow>
            <PropRow label="Updated" icon={ClockIcon}>
              <span className="px-1 text-xs text-muted-foreground">
                <RelTime iso={memory.updated} now={now} /> · created <RelTime iso={memory.created} now={now} />
              </span>
            </PropRow>
          </div>

          <BodySection memory={memory} loading={!loaded} />

          <MemoryLinks memory={memory} all={all} onNavigate={onNavigate} />

          <Chain id={memory.id} all={all} onNavigate={onNavigate} />
        </div>
      </ScrollPane>
      <MemoryDialog open={supersedeOpen} onOpenChange={setSupersedeOpen} supersede={memory} onCreated={(m) => onNavigate(m.id)} />
    </div>
  );
}

function PanelBar({ children, onClose }: { children?: ReactNode; onClose: () => void }) {
  return (
    <div className="flex h-12 shrink-0 items-center gap-2 border-b px-4">
      {children}
      <Button variant="ghost" size="icon-sm" className={children ? "" : "ml-auto"} onClick={onClose} aria-label="Close">
        <XIcon />
      </Button>
    </div>
  );
}

function EditableTitle({ unsavedKey, value, onSave, struck }: { unsavedKey: string; value: string; onSave: (v: string) => void; struck?: boolean }) {
  const controller = useDetailDraftController();
  const [draft, setDraft] = useDetailDraftState<string | null>("memory-title", null);
  const [base, setBase] = useDetailDraftState("memory-title-base", value);
  const dirty = draft !== null && draft.trim() !== base;
  const conflict = dirty && value !== base;
  useUnsaved(unsavedKey, draft !== null && draft !== base, { retained: true });
  if (draft !== null) {
    return (
      <div>
        <textarea
          autoFocus
          aria-label="Memory title"
          data-detail-field="memory-title"
          value={draft}
          rows={1}
          onChange={(e) => setDraft(e.target.value)}
          onBlur={() => {
            if (controller?.isRelocating() || conflict) return;
            // An untouched editor must not write its old snapshot over a concurrent rename.
            if (value === base && draft.trim() && draft.trim() !== value) onSave(draft.trim());
            setDraft(null);
            setUnsaved(unsavedKey, false);
          }}
          onKeyDown={(e) => {
            if (e.key === "Enter") {
              e.preventDefault();
              (e.target as HTMLTextAreaElement).blur();
            } else if (e.key === "Escape") {
              e.stopPropagation();
              setDraft(null);
            }
          }}
          className="field-sizing-content w-full resize-none rounded-md bg-transparent font-heading text-(length:--text-sheet-title) leading-tight font-medium tracking-[-0.03em] outline-none ring-2 ring-ring"
        />
        {conflict && (
          <SourceConflictNotice
            field="title"
            onKeep={() => {
              if (draft.trim() && draft.trim() !== value) onSave(draft.trim());
              setDraft(null);
              setUnsaved(unsavedKey, false);
            }}
            onReload={() => setDraft(null)}
          />
        )}
      </div>
    );
  }
  return (
    <h2
      className={cn("cursor-text rounded-md font-heading text-(length:--text-sheet-title) leading-tight font-medium tracking-[-0.03em] hover:bg-muted/50", struck && "line-through decoration-muted-foreground/50")}
      onClick={() => {
        setBase(value);
        setDraft(value);
      }}
      title="Click to edit"
    >
      {value}
    </h2>
  );
}

function OwnerValue({ owner }: { owner: string | null }) {
  const members = useMemberMap();
  if (!owner) return <span className="px-1 text-xs text-muted-foreground">—</span>;
  const m = members.get(owner);
  return (
    <span className="inline-flex items-center gap-1.5 px-1 text-[13px]">
      <MemberAvatar id={owner} size="sm" />
      {m?.name ?? owner}
      {m?.kind === "agent" && <span className="text-xs text-muted-foreground">agent</span>}
    </span>
  );
}

export function ProjectSelect({ value, onChange }: { value: string | null; onChange: (id: string) => void }) {
  const projects = useProjects().data ?? [];
  const title = projects.find((p) => p.id === value)?.title ?? value;
  return (
    <Select value={value ?? NONE} onValueChange={(v) => v !== NONE && onChange(v)}>
      <SelectTrigger aria-label="Project" size="sm" className="h-7 w-full max-w-56 border-transparent bg-transparent px-1.5 shadow-none hover:bg-muted dark:bg-transparent">
        <SelectValue>{value ? title : <span className="text-muted-foreground">No project</span>}</SelectValue>
      </SelectTrigger>
      <SelectContent>
        {!value && <SelectItem value={NONE}>No project</SelectItem>}
        {selectableProjects(projects, value).map((p) => (
          <SelectItem key={p.id} value={p.id}>
            {p.title}
          </SelectItem>
        ))}
      </SelectContent>
    </Select>
  );
}

function ExpiryEditor({ memory, now, onSet }: { memory: Memory; now: Date; onSet: (v: string) => void }) {
  const [custom, setCustom] = useState(false);
  return (
    <div className="flex flex-wrap items-center gap-1.5 px-1">
      {memory.expires ? <ExpiryBadge expires={memory.expires} now={now} /> : <span className="text-xs text-muted-foreground">Never</span>}
      {custom ? (
        <InlineInput
          unsavedKey={`memory:${memory.id}:field:7d, 2w, 2026-12-01`}
          autoFocus
          value=""
          placeholder="7d, 2w, 2026-12-01"
          onSave={(v) => {
            if (v.trim()) onSet(v.trim());
            setCustom(false);
          }}
        />
      ) : (
        <DropdownMenu>
          <DropdownMenuTrigger asChild>
            <Button variant="ghost" size="xs" className="text-muted-foreground">
              Change
            </Button>
          </DropdownMenuTrigger>
          <DropdownMenuContent align="start">
            <DropdownMenuItem onSelect={() => onSet("7d")}>In 1 week</DropdownMenuItem>
            <DropdownMenuItem onSelect={() => onSet("30d")}>In 30 days</DropdownMenuItem>
            <DropdownMenuItem onSelect={() => onSet("90d")}>In 90 days</DropdownMenuItem>
            <DropdownMenuItem onSelect={() => setCustom(true)}>Custom…</DropdownMenuItem>
            {memory.expires && (
              <>
                <DropdownMenuSeparator />
                <DropdownMenuItem onSelect={() => onSet("none")}>Never expire</DropdownMenuItem>
              </>
            )}
          </DropdownMenuContent>
        </DropdownMenu>
      )}
    </div>
  );
}

function InlineInput({ unsavedKey, value, placeholder, onSave, autoFocus }: { unsavedKey: string; value: string; placeholder?: string; onSave: (v: string) => void; autoFocus?: boolean }) {
  const controller = useDetailDraftController();
  const field = `memory-input-${placeholder ?? "value"}`;
  const [draft, setDraft] = useDetailDraftState<string | null>(field, null);
  useUnsaved(unsavedKey, draft !== null && draft !== value, { retained: true });
  return (
    <input
      autoFocus={autoFocus}
      data-detail-field={field}
      aria-label={placeholder}
      value={draft ?? value}
      placeholder={placeholder}
      onChange={(e) => setDraft(e.target.value)}
      onBlur={() => {
        if (controller?.isRelocating()) return;
        if (draft !== null && draft !== value) onSave(draft);
        setDraft(null);
        // A save can unmount this input in the same commit, before the hook sees the clean draft.
        setUnsaved(unsavedKey, false);
      }}
      onKeyDown={(e) => {
        if (e.key === "Enter") (e.target as HTMLInputElement).blur();
        if (e.key === "Escape") {
          e.stopPropagation();
          e.preventDefault();
          setDraft(null);
        }
      }}
      className="h-7 w-full min-w-0 rounded-md border border-transparent bg-transparent px-1.5 text-[13px] outline-none placeholder:text-muted-foreground hover:bg-muted focus:border-ring focus:bg-background"
    />
  );
}

function BodySection({ memory, loading }: { memory: Memory; loading: boolean }) {
  const setBody = useSetMemoryBody();
  const append = useAppendMemory();
  const drafts = useDetailDraftController();
  const [saving, setSaving] = useDetailDraftState("memory-body-saving", false);
  const [mode, setMode] = useDetailDraftState<"view" | "edit" | "append">("memory-body-mode", "view");
  const [draft, setDraft] = useDetailDraftState("memory-body-draft", "");
  const [base, setBase] = useDetailDraftState("memory-body-base", "");
  const [appendOnly, setAppendOnly] = useDetailDraftState("memory-body-append-only", false);
  const [refused, setRefused] = useDetailDraftState("memory-body-refused", false);
  const body = memory.body ?? "";
  const unsavedKey = `memory:${memory.id}:body`;
  useUnsaved(unsavedKey, mode !== "view" && (mode === "append" ? draft.trim() !== "" : draft !== base), { retained: true });

  const startEdit = () => {
    setBase(body);
    setDraft(body);
    setRefused(false);
    setMode(appendOnly ? "append" : "edit");
    if (appendOnly) setDraft("");
  };
  // The source moved under the draft: saving needs an explicit choice (R26). Not judged until the
  // body has been read; the core trims a body on both ends.
  const moved = mode === "edit" && !saving && !loading && (refused || body.trim() !== base.trim());
  const readLatest = useLatestMemory();
  /** `over`: the newer memory the operator chose to replace with their draft; it is the baseline. */
  const save = async (over?: Memory) => {
    if (loading || saving || (mode === "append" && !draft.trim())) return;
    if (moved && !over) return;
    if (mode !== "append" && draft === (over?.body ?? body)) {
      setMode("view");
      return;
    }
    setSaving(true);
    try {
      if (mode === "append") await append.mutateAsync({ memory, text: draft, timestamp: true });
      else await setBody.mutateAsync({ memory: over ?? memory, body: draft, expected: await bodySha256((over ? (over.body ?? "") : base).trim()) });
      setRefused(false);
      if (!drafts || (drafts.read("memory-body-draft", draft) === draft && drafts.read("memory-body-mode", mode) === mode)) {
        setMode("view");
        setUnsaved(unsavedKey, false);
      } else if (mode !== "append") {
        // Still editing: what was just saved is what the next save starts from.
        setBase(draft.trim());
      }
    } catch (e) {
      if (mode !== "append" && isUnknownTool(e)) {
        setAppendOnly(true);
        toast.warning("This host can’t replace memory bodies yet", { description: "Your edit was kept in the editor. Append it as a new section instead." });
      }
      if (mode !== "append" && isBodyConflict(e)) setRefused(true);
      // Mutation hooks report other errors and retain the draft.
    } finally {
      setSaving(false);
    }
  };

  return (
    <section>
      <div className="mb-2 flex items-center gap-2">
        <h3 className="text-[13px] font-semibold">Details</h3>
        {mode === "view" && (
          <div className="ml-auto flex items-center gap-1">
            <Button
              variant="ghost"
              size="xs"
              className="text-muted-foreground"
              disabled={loading}
              onClick={() => {
                setDraft("");
                setMode("append");
              }}
            >
              <ShardsGlyph.add /> Append
            </Button>
            <Button id="memory-edit-body" variant="ghost" size="xs" className="text-muted-foreground" disabled={loading} onClick={startEdit}>
              <PencilIcon /> Edit
              <Kbd keys="e" className="ml-0.5" />
            </Button>
          </div>
        )}
      </div>
      {mode === "view" ? (
        loading ? (
          <Skeleton className="h-20 w-full" />
        ) : body.trim() ? (
          <div className="rounded-2xl border border-border/70 bg-card px-4 py-3 ring-1 ring-border">
            <Markdown>{body}</Markdown>
          </div>
        ) : (
          <button
            type="button"
            onClick={startEdit}
            className="w-full rounded-xl border border-dashed px-4 py-5 text-center text-[13px] text-muted-foreground hover:border-foreground/20 hover:bg-muted/40"
          >
            No details yet — add context, evidence or links.
          </button>
        )
      ) : (
        <div className="space-y-2">
          {moved && (
            <SourceConflictNotice
              field="body"
              onKeep={() => void readLatest(memory.id).then((latest) => latest && save(latest))}
              onReload={() =>
                void readLatest(memory.id).then((latest) => {
                  if (!latest) return;
                  setDraft(latest.body ?? "");
                  setBase(latest.body ?? "");
                  setRefused(false);
                })
              }
            />
          )}
          {mode === "edit" && appendOnly && (
            <Banner tone="warning" icon={AlertTriangleIcon}>
              This host can only append to memories. Switch to Append to add your text as a new section.
            </Banner>
          )}
          <Textarea
            autoFocus
            aria-label="Memory body"
            data-detail-field="memory-body"
            value={draft}
            onChange={(e) => setDraft(e.target.value)}
            onKeyDown={(e) => {
              if ((e.metaKey || e.ctrlKey) && e.key === "Enter") void save();
              if (e.key === "Escape") {
                e.stopPropagation();
                setMode("view");
              }
            }}
            placeholder={mode === "append" ? "Add to this memory (a timestamped section is appended)…" : "Markdown…"}
            className="min-h-40 font-mono text-[13px] leading-relaxed"
          />
          <div className="flex items-center gap-2">
            <span className="text-xs text-muted-foreground">
              <Kbd keys="mod+enter" /> save · <Kbd keys="escape" /> cancel
            </span>
            <div className="ml-auto flex gap-1.5">
              {mode === "edit" && appendOnly && (
                <Button variant="outline" size="sm" onClick={() => setMode("append")}>
                  Append instead
                </Button>
              )}
              <Button variant="ghost" size="sm" onClick={() => setMode("view")}>
                Cancel
              </Button>
              <Button size="sm" onClick={() => void save()} disabled={loading || saving || moved}>
                {mode === "append" ? "Append" : "Save"}
              </Button>
            </div>
          </div>
        </div>
      )}
    </section>
  );
}

function Chain({ id, all, onNavigate }: { id: string; all: Memory[]; onNavigate: (id: string) => void }) {
  const { chain, broken } = useMemo(() => supersessionChain(id, all), [id, all]);
  if (chain.length < 2 && !broken) return null;
  return (
    <section>
      <h3 className="mb-2 text-[13px] font-semibold">Supersession chain</h3>
      <ol className="relative space-y-0.5 pl-1">
        {chain.map((m, i) => {
          const current = m.id === id;
          const last = i === chain.length - 1 && !broken;
          return (
            <li key={m.id} className="relative flex items-start gap-3">
              <div className="flex flex-col items-center self-stretch pt-2">
                <span className={cn("size-2.5 shrink-0 rounded-full ring-2 ring-background", current ? "bg-primary" : m.superseded_by ? "bg-muted-foreground/40" : "bg-success")} />
                {!last && <span className="mt-1 w-px flex-1 bg-border" />}
              </div>
              <button
                type="button"
                disabled={current}
                onClick={() => onNavigate(m.id)}
                className={cn("mb-1 min-w-0 flex-1 rounded-md px-2 py-1 text-left text-[13px] hover:bg-muted disabled:hover:bg-transparent", current && "bg-accent")}
              >
                <span className={cn("block truncate", m.superseded_by && "text-muted-foreground line-through decoration-muted-foreground/40", current && "font-medium")}>{m.title}</span>
                <span className="text-xs text-muted-foreground">
                  {m.id} · <RelTime iso={m.created} />
                </span>
              </button>
            </li>
          );
        })}
        {broken && (
          <li className="flex items-center gap-2 pl-0.5 text-xs text-warning">
            <AlertTriangleIcon className="size-3.5" /> Points at missing memory {broken}
          </li>
        )}
      </ol>
    </section>
  );
}
