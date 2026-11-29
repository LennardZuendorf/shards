/**
 * The "Filter" popover on task list views (R44): one checkbox section per filter. Values inside a
 * section combine with OR, sections with AND. It edits the list's query text: the sections it owns
 * are rewritten, any other part of the query (`#Project`, `search:`, a custom clause) is kept. An
 * active filter puts a dot on the trigger; the choices show as chips under the view header.
 */
import { BookmarkPlusIcon, ListFilterIcon } from "lucide-react";
import { useMemo, useState, type ReactNode } from "react";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { openNewView } from "@/components/views/dialog-store";
import { useListQuery } from "@/components/views/use-list-query";
import { BUCKET_LABEL, BUCKET_ORDER } from "@/lib/dates";
import { useLabels, useMembers } from "@/lib/hooks";
import { PRIORITY_META } from "@/lib/priority";
import { canSaveAsView } from "@/lib/saved-views";
import { PRIORITIES, type Priority } from "@/lib/types";
import type { TaskFilters, ViewId } from "@/lib/ui-contract";
import { composeMenuQuery, splitMenuFilters, type MenuQueryContext } from "@/lib/view-options";
import { useActingMe } from "./hooks";

export interface FilterMenuProps {
  /** Kept for the views that pass their v1 filters; the menu reads and writes the list's query itself. */
  filters?: TaskFilters;
  onChange?: (filters: TaskFilters) => void;
  /** The list this menu filters; defaults to the list the route shows. */
  view?: ViewId | null;
}

function Section({ title, children }: { title: string; children: ReactNode }) {
  return (
    <fieldset className="space-y-1">
      <legend className="mb-1 text-xs font-medium tracking-wide text-muted-foreground uppercase">{title}</legend>
      {children}
    </fieldset>
  );
}

function Option({ label, checked, onToggle }: { label: ReactNode; checked: boolean; onToggle: () => void }) {
  return (
    <label className="flex cursor-pointer items-center gap-2 rounded-md px-1 py-0.5 text-[13px] hover:bg-accent">
      <Checkbox checked={checked} onCheckedChange={onToggle} />
      <span className="min-w-0 flex-1 truncate">{label}</span>
    </label>
  );
}

const toggled = <T,>(list: readonly T[] | undefined, v: T): T[] | undefined => {
  const cur = list ?? [];
  const next = cur.includes(v) ? cur.filter((x) => x !== v) : [...cur, v];
  return next.length ? next : undefined;
};

/** `filters` with one key set, or removed when `value` is undefined. */
function withKey<K extends keyof TaskFilters>(f: TaskFilters, key: K, value: TaskFilters[K] | undefined): TaskFilters {
  const next = { ...f };
  if (value === undefined) delete next[key];
  else next[key] = value;
  return next;
}

const sameId = (a: string, b: string) => a.toLowerCase() === b.toLowerCase();

export function FilterMenu({ view }: FilterMenuProps) {
  const list = useListQuery(view);
  const labels = useLabels();
  const { data: members } = useMembers();
  const me = useActingMe();
  const [open, setOpen] = useState(false);
  const ctx: MenuQueryContext = useMemo(() => {
    const byName = new Map((members ?? []).map((m) => [m.name.toLowerCase(), m.id]));
    const byId = new Map((members ?? []).map((m) => [m.id, m.name]));
    return { me, resolveMember: (name) => byName.get(name.toLowerCase()) ?? null, memberName: (id) => byId.get(id) ?? id };
  }, [members, me]);
  const { filters, rest } = useMemo(() => splitMenuFilters(list.query, ctx), [list.query, ctx]);
  const apply = (next: TaskFilters) => list.setQuery(composeMenuQuery(next, rest, ctx));
  // A stored label that no open task carries any more stays listed, so it can be unchecked.
  const labelNames = useMemo(() => {
    const names = labels.map((l) => l.name);
    for (const l of filters.labels ?? []) if (!names.includes(l)) names.push(l);
    return names;
  }, [labels, filters.labels]);
  const active = list.query.trim() !== "";
  const toggleAssignee = (id: string) => {
    const cur = filters.assignees ?? [];
    const next = cur.some((a) => sameId(a, id)) ? cur.filter((a) => !sameId(a, id)) : [...cur, id];
    apply(withKey(filters, "assignees", next.length ? next : undefined));
  };
  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger asChild>
        <Button variant="ghost" size="sm" aria-label="Filter tasks" className="relative text-muted-foreground" data-filter-trigger="">
          <ListFilterIcon /> <span className="hidden @2xl/view:inline">Filter</span>
          {active && <span aria-hidden className="absolute top-1 right-1 size-1.5 rounded-full bg-foreground" data-active-dot="" />}
        </Button>
      </PopoverTrigger>
      <PopoverContent align="end" className="max-h-[70svh] w-72 space-y-3 overflow-y-auto p-3" data-filter-menu="">
        <Section title="Priority">
          {PRIORITIES.map((p: Priority) => (
            <Option key={p} label={PRIORITY_META[p].label} checked={!!filters.priority?.includes(p)} onToggle={() => apply(withKey(filters, "priority", toggled(filters.priority, p)))} />
          ))}
        </Section>
        <Section title="Due">
          {BUCKET_ORDER.map((b) => (
            <Option key={b} label={BUCKET_LABEL[b]} checked={!!filters.due?.includes(b)} onToggle={() => apply(withKey(filters, "due", toggled(filters.due, b)))} />
          ))}
        </Section>
        {labelNames.length > 0 && (
          <Section title="Label">
            {labelNames.map((l) => (
              <Option key={l} label={`@${l}`} checked={!!filters.labels?.includes(l)} onToggle={() => apply(withKey(filters, "labels", toggled(filters.labels, l)))} />
            ))}
          </Section>
        )}
        <Section title="Assignee">
          {(members ?? []).map((m) => (
            <Option key={m.id} label={m.name} checked={!!filters.assignees?.some((a) => sameId(a, m.id))} onToggle={() => toggleAssignee(m.id)} />
          ))}
          <Option label="Unassigned" checked={!!filters.assignees?.includes("")} onToggle={() => toggleAssignee("")} />
        </Section>
        <Section title="More">
          <Option label="Has deadline" checked={filters.hasDeadline === true} onToggle={() => apply(withKey(filters, "hasDeadline", filters.hasDeadline === true ? undefined : true))} />
          <Option label="Blocked" checked={filters.blocked === true} onToggle={() => apply(withKey(filters, "blocked", filters.blocked === true ? undefined : true))} />
        </Section>
        <div className="flex items-center justify-between gap-2">
          {list.view && canSaveAsView(list.view) && !list.view.startsWith("view:") ? (
            <Button
              variant="ghost"
              size="xs"
              className="text-muted-foreground"
              onClick={() => {
                setOpen(false);
                openNewView({ fromCurrent: true });
              }}
            >
              <BookmarkPlusIcon /> Save as view…
            </Button>
          ) : (
            <span />
          )}
          {active && (
            <Button variant="ghost" size="xs" className="text-muted-foreground" onClick={() => list.setQuery("")}>
              Clear filters
            </Button>
          )}
        </div>
      </PopoverContent>
    </Popover>
  );
}
