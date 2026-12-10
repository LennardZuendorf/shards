/**
 * The filter query bar under a task list's header (R44, ttv/12): one line that is either the
 * query text (token highlighting, suggestions, an inline error that keeps the last valid result)
 * or the friendly chips for a simple query, plus the live result count, the Chips | Query toggle
 * and an optional close button. The applied query is always one that parses; text that does
 * not parse stays a local draft next to its error.
 */
import { CircleAlertIcon, CodeIcon, ListFilterIcon, XIcon } from "lucide-react";
import { ShardsGlyph } from "@/components/shared/ShardsIcon";
import { useContext, useId, useLayoutEffect, useMemo, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import { Button } from "@/components/ui/button";
import { useViewQueryContext } from "@/components/views/use-view-query";
import { useListQuery } from "@/components/views/use-list-query";
import { useMemberMap, useProjects, useWorkingSet } from "@/lib/hooks";
import { archivePolicyFor } from "@/lib/archive";
import { canonicalQuery, mergeQueries, scopeQueryFor, tasksForQuery } from "@/lib/saved-views";
import { memberDirectory, parseQuery, queryToChips, suggest, tokenize, type QueryToken, type Suggestion } from "@/lib/task-query";
import type { ViewId } from "@/lib/ui-contract";
import { chipLabel } from "@/lib/view-options";
import { cn } from "@/lib/utils";
import { useFilteredToZero } from "./filtered-to-zero";
import { usePersistentState } from "./persistent";
import { FilterEditorContext } from "./filter-editor";

export type QueryBarMode = "chips" | "query";

const MODE_KEY = "shards.queryBar.mode";
const isMode = (v: unknown): v is QueryBarMode => v === "chips" || v === "query";

/* ------------------------------------------------------------ highlight */

function tokenClass(t: QueryToken): string {
  switch (t.kind) {
    case "operator":
      return "text-muted-foreground";
    case "term":
      return /^(overdue|due before)/i.test(t.text) ? "rounded-sm bg-warning/15 font-medium text-warning" : "rounded-sm bg-muted font-medium text-foreground";
    case "error":
      return "text-destructive underline decoration-wavy decoration-1 underline-offset-4";
    default:
      return "text-foreground";
  }
}

/** The text of `text` with each token wrapped; the characters stay exactly where the input draws them. */
function Highlight({ text, tokens }: { text: string; tokens: readonly QueryToken[] }) {
  const out: ReactNode[] = [];
  let at = 0;
  for (const t of tokens) {
    if (t.start < at || t.end <= t.start || t.end > text.length) continue;
    if (t.start > at) out.push(text.slice(at, t.start));
    out.push(
      <span key={t.start} className={tokenClass(t)} data-token={t.kind}>
        {text.slice(t.start, t.end)}
      </span>,
    );
    at = t.end;
  }
  if (at < text.length) out.push(text.slice(at));
  return <>{out}</>;
}

/* ---------------------------------------------------------------- chips */

/** The applied query as removable chips; a query chips cannot show is one "Custom query" chip. */
export function QueryChips({ query, setQuery, onEdit }: { query: string; setQuery: (q: string) => void; onEdit: () => void }) {
  const members = useMemberMap();
  const projects = useProjects();
  const zero = useFilteredToZero();
  const parsed = useMemo(() => parseQuery(query), [query]);
  const directory = useMemo(() => memberDirectory(members.values()), [members]);
  const chips = parsed.ok ? queryToChips(parsed.ast) : null;
  if (!query.trim()) return <span className="text-[13px] text-muted-foreground">No filter. Pick one from Filter, or switch to Query to type one.</span>;
  const memberName = directory.memberLabel;
  const projectName = (name: string) => projects.data?.find((p) => p.id.toLowerCase() === name.toLowerCase())?.title ?? name;
  return (
    <div className="flex min-w-0 flex-wrap items-center gap-2" role="group" aria-label="Active filters" data-filter-chips="">
      {chips ? (
        chips.map((c) => {
          const label = chipLabel(c, memberName, projectName);
          return (
            <span key={`${c.field}:${label}`} className="inline-flex h-7 items-center gap-1 rounded-full bg-muted pr-1 pl-3 text-[13px] text-foreground" data-filter-chip={c.field}>
              {label}
              <button
                type="button"
                aria-label={`Remove filter ${label}`}
                onClick={() => setQuery(c.remove(query))}
                className="inline-flex size-[22px] items-center justify-center rounded-full text-muted-foreground outline-none hover:bg-foreground/10 hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring"
              >
                <XIcon className="size-3" />
              </button>
            </span>
          );
        })
      ) : (
        <button
          type="button"
          onClick={onEdit}
          title={query}
          aria-label="Custom query: edit as query"
          className="inline-flex h-7 items-center gap-1.5 rounded-full bg-muted px-3 text-[13px] text-foreground outline-none hover:bg-foreground/10 focus-visible:ring-2 focus-visible:ring-ring"
          data-filter-chip="custom"
        >
          <CodeIcon className="size-3" /> Custom query
        </button>
      )}
      {/* The "filtered to zero" empty state carries the one Clear filters button. */}
      {!zero && (
        <Button variant="ghost" size="xs" className="text-muted-foreground" onClick={() => setQuery("")}>
          Clear filters
        </Button>
      )}
    </div>
  );
}

/* --------------------------------------------------------------- the bar */

const KIND_HINT: Record<Suggestion["kind"], string> = { term: "term", operator: "operator", project: "project", label: "label", member: "member", value: "value" };

export function QueryBar({ view, defaultMode = "chips", resultCount, collapsible = false }: { view: ViewId; defaultMode?: QueryBarMode; resultCount?: { n: number; of: number }; collapsible?: boolean }) {
  const headerEditor = useContext(FilterEditorContext);
  const editor = collapsible ? headerEditor : null;
  const editing = editor?.editing ?? false;
  const { query, setQuery } = useListQuery(view);
  const ctx = useViewQueryContext();
  const ws = useWorkingSet(view);
  const [pref, setPref] = usePersistentState<unknown>(MODE_KEY, null);
  const mode: QueryBarMode = editing ? "query" : isMode(pref) ? pref : defaultMode;
  const ids = useId();
  const listId = `${ids}-list`;
  const errId = `${ids}-error`;

  const standaloneInput = useRef<HTMLInputElement>(null);
  const inputRef = editor?.input ?? standaloneInput;
  const caretAfter = useRef<number | null>(null);
  const [draft, setDraft] = useState<{ forQuery: string; text: string } | null>(null);
  const [cursor, setCursor] = useState(0);
  const [scroll, setScroll] = useState(0);
  const [focused, setFocused] = useState(false);
  const [armed, setArmed] = useState(false);
  const [active, setActive] = useState(-1);
  const focusEditor = useRef(false);

  const text = draft && draft.forQuery === query ? draft.text : query;
  const parsed = useMemo(() => parseQuery(text), [text]);
  const error = parsed.ok ? null : parsed.error;
  const tokens = useMemo(() => tokenize(text), [text]);
  const suggestions = useMemo(() => (armed && focused ? suggest(text, cursor, ctx.query) : []), [armed, focused, text, cursor, ctx.query]);
  const listOpen = suggestions.length > 0;

  useLayoutEffect(() => {
    if (editing) inputRef.current?.focus();
  }, [editing, inputRef]);

  useLayoutEffect(() => {
    const el = inputRef.current;
    if (!el) return;
    if (focusEditor.current) {
      el.focus();
      focusEditor.current = false;
    }
    if (caretAfter.current !== null) {
      el.setSelectionRange(caretAfter.current, caretAfter.current);
      setCursor(caretAfter.current);
      caretAfter.current = null;
    }
    setScroll(el.scrollLeft);
  }, [text, mode, inputRef]);

  // The result count: the list's own scope narrowed by the query, over the list's own working set
  // (R35), so the number is never larger than the rows. A drop view's set needs the project
  // metadata, so its count waits for it instead of counting work the list will take back.
  const waitsForProjects = archivePolicyFor(view) === "drop" && !ws.ready;
  const loaded = ws.query.data !== undefined;
  const count = useMemo(() => {
    if (!loaded || !query.trim() || waitsForProjects) return null;
    if (resultCount) return resultCount;
    const scope = scopeQueryFor(view);
    const all = tasksForQuery(ws.tasks, scope, ctx.query);
    const hit = tasksForQuery(ws.tasks, mergeQueries(scope, query), ctx.query);
    return all.ok && hit.ok ? { n: hit.tasks.length, of: all.tasks.length } : null;
  }, [loaded, waitsForProjects, ws.tasks, view, query, ctx.query, resultCount]);

  const edit = (next: string, caret: number, arm = true) => {
    setCursor(caret);
    setArmed(arm);
    setActive(-1);
    // Text that parses is the applied query; text that does not stays a draft beside its error.
    if (parseQuery(next).ok) {
      setDraft(null);
      setQuery(next);
    } else setDraft({ forQuery: query, text: next });
  };

  const accept = (s: Suggestion) => {
    const next = text.slice(0, s.from) + s.text + text.slice(s.to);
    const caret = s.from + s.text.length;
    caretAfter.current = caret;
    edit(next, caret, s.kind === "term" && /(: |#|@)$/.test(s.text));
    inputRef.current?.focus();
  };

  const onKeyDown = (e: KeyboardEvent<HTMLInputElement>) => {
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      if (!armed) {
        setArmed(true);
        setCursor(e.currentTarget.selectionStart ?? text.length);
        setActive(-1);
        return;
      }
      if (!suggestions.length) return;
      const step = e.key === "ArrowDown" ? 1 : -1;
      const n = suggestions.length;
      setActive((a) => (a === -1 ? (step > 0 ? 0 : n - 1) : (a + step + n) % n));
      return;
    }
    if (e.key === "Enter" && listOpen && active >= 0) {
      e.preventDefault();
      accept(suggestions[active]);
      return;
    }
    if (e.key === "Tab" && !e.shiftKey && listOpen) {
      const pick = active >= 0 ? suggestions[active] : suggestions[0];
      const typed = text.slice(pick.from, cursor).trim().length > 0;
      if (active >= 0 || typed) {
        e.preventDefault();
        accept(pick);
      }
      return;
    }
    if (e.key === "Escape" && (armed || listOpen)) {
      e.preventDefault();
      e.stopPropagation();
      setArmed(false);
      setActive(-1);
    }
  };

  const setMode = (m: QueryBarMode) => {
    editor?.setEditing(m === "query");
    setPref(m);
    if (m === "chips" && !query.trim()) editor?.trigger.current?.focus();
  };
  const closeEditor = () => {
    setDraft(null);
    setArmed(false);
    setMode("chips");
    editor?.trigger.current?.focus();
  };
  const errorAt = error ? text.slice(error.pos, error.pos + error.length).trim() : "";

  if (collapsible && !editing && !query.trim()) return null;

  return (
    <div className="relative mb-4 grid gap-2" data-query-bar="">
      <div
        className={cn(
          "relative flex min-h-(--task-query-h) flex-wrap items-center gap-x-3 gap-y-1 rounded-[var(--radius-control)] py-1.5 pr-2 pl-3.5 ring-1 ring-input focus-within:ring-2 focus-within:ring-ring",
          error && "ring-destructive/60 focus-within:ring-destructive",
        )}
      >
        <ListFilterIcon className="size-4 shrink-0 text-muted-foreground" aria-hidden />
        <div className="min-w-0 flex-1 basis-48">
          {mode === "query" ? (
            <div className="relative h-8 font-mono text-[13px] leading-8">
              <div aria-hidden className="pointer-events-none absolute inset-0 overflow-hidden whitespace-pre" data-view-query="">
                <span className="inline-block" style={{ transform: `translateX(${-scroll}px)` }}>
                  <Highlight text={text} tokens={tokens} />
                </span>
              </div>
              <input
                ref={inputRef}
                type="text"
                role="combobox"
                aria-label="Filter query"
                aria-expanded={listOpen}
                aria-controls={listId}
                aria-autocomplete="list"
                aria-activedescendant={listOpen && active >= 0 ? `${ids}-opt-${active}` : undefined}
                aria-invalid={error ? true : undefined}
                aria-describedby={error ? errId : undefined}
                value={text}
                placeholder="(today | overdue) & p1 & assigned to: me"
                spellCheck={false}
                autoComplete="off"
                autoCapitalize="off"
                onChange={(e) => edit(e.target.value, e.target.selectionStart ?? e.target.value.length)}
                onKeyDown={onKeyDown}
                onSelect={(e) => setCursor(e.currentTarget.selectionStart ?? 0)}
                onScroll={(e) => setScroll(e.currentTarget.scrollLeft)}
                onFocus={() => {
                  setFocused(true);
                  editor?.setEditing(true);
                }}
                onBlur={() => {
                  setFocused(false);
                  setArmed(false);
                  if (parsed.ok) {
                    const canon = canonicalQuery(text);
                    if (canon !== query) setQuery(canon);
                    setDraft(null);
                  }
                }}
                className="absolute inset-0 w-full bg-transparent font-mono text-[13px] text-transparent caret-foreground outline-none placeholder:text-muted-foreground selection:bg-primary/20"
              />
            </div>
          ) : (
            <QueryChips
              query={query}
              setQuery={(next) => {
                setQuery(next);
                if (!next.trim()) editor?.trigger.current?.focus();
              }}
              onEdit={() => {
                focusEditor.current = true;
                setMode("query");
              }}
            />
          )}
        </div>
        <div className="ml-auto flex shrink-0 items-center gap-2">
          {count && (
            <span role="status" className="px-1 font-mono text-xs text-muted-foreground tabular-nums" data-query-count="">
              {count.n} of {count.of}
              <span className="sr-only"> tasks match</span>
            </span>
          )}
          <div role="group" aria-label="Filter display" className="inline-flex rounded-lg bg-muted p-0.5">
            {(["chips", "query"] as const).map((m) => (
              <button
                key={m}
                type="button"
                aria-pressed={mode === m}
                onClick={() => setMode(m)}
                className={cn(
                  "inline-flex h-7 items-center gap-1.5 rounded-md px-2.5 text-xs outline-none focus-visible:ring-2 focus-visible:ring-ring",
                  mode === m ? "bg-background text-foreground ring-1 ring-border" : "text-muted-foreground hover:text-foreground",
                )}
              >
                {m === "chips" ? <ShardsGlyph.label className="size-3" aria-hidden /> : <CodeIcon className="size-3" aria-hidden />}
                {m === "chips" ? "Chips" : "Query"}
              </button>
            ))}
          </div>
          {editing && <Button variant="ghost" size="icon-sm" aria-label="Close query editor" onClick={closeEditor}><XIcon /></Button>}
        </div>
        {mode === "query" && listOpen && (
          <div className="absolute top-full left-0 z-30 mt-1.5 w-[min(30rem,100%)] overflow-hidden rounded-[var(--radius-tray)] bg-popover text-popover-foreground ring-1 ring-border">
            <ul id={listId} role="listbox" aria-label="Filter suggestions" className="max-h-80 overflow-y-auto p-2">
              {suggestions.map((s, i) => (
                <li
                  key={`${s.kind}:${s.label}`}
                  id={`${ids}-opt-${i}`}
                  role="option"
                  aria-selected={i === active}
                  // Keep the focus in the field: a click accepts without a blur.
                  onMouseDown={(e) => e.preventDefault()}
                  onClick={() => accept(s)}
                  className={cn("flex h-9 cursor-pointer items-center justify-between gap-3 rounded-[var(--radius-control)] px-3 font-mono text-[13px]", i === active ? "bg-muted" : "hover:bg-(--task-row-hover)")}
                >
                  <span className="truncate">{s.label}</span>
                  <span className="shrink-0 text-xs text-muted-foreground">{KIND_HINT[s.kind]}</span>
                </li>
              ))}
            </ul>
            <p aria-hidden className="border-t px-5 py-2.5 text-xs text-muted-foreground">
              ↑↓ move · Tab accept · Esc close · &amp; and · | or · ! not
            </p>
          </div>
        )}
      </div>

      {error && (
        <p id={errId} role="status" className="flex items-start gap-1.5 px-1 text-xs text-destructive" data-query-error="">
          <CircleAlertIcon className="mt-px size-3.5 shrink-0" aria-hidden />
          <span>
            {error.message}
            {errorAt && errorAt.length <= 32 ? ` · at “${errorAt}”` : ""}, character {error.pos + 1}. Showing the last valid results.
          </span>
        </p>
      )}
    </div>
  );
}
