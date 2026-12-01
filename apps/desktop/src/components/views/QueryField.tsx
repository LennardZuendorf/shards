/** A filter-query text field with live validation (the parser's message and position) and a match count. */
import { useId } from "react";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { useTasks } from "@/lib/hooks";
import { tasksForQuery } from "@/lib/saved-views";
import { parseQuery, queryProjectRefs } from "@/lib/task-query";
import { useViewQueryContext } from "./use-view-query";

export function QueryField({ value, onChange, autoFocus }: { value: string; onChange: (v: string) => void; autoFocus?: boolean }) {
  const id = useId();
  const tasks = useTasks();
  const ctx = useViewQueryContext();
  const parsed = parseQuery(value);
  const matches = parsed.ok && tasks.data ? tasksForQuery(tasks.data, value, ctx.query) : null;
  const n = matches && matches.ok ? matches.tasks.length : null;
  const refs = queryProjectRefs(value, ctx.query.projects ?? []);
  return (
    <div className="grid gap-1.5">
      <Label htmlFor={id}>Filter query</Label>
      <Input
        id={id}
        autoFocus={autoFocus}
        value={value}
        onChange={(e) => onChange(e.target.value)}
        placeholder="(today | overdue) & p1 & assigned to: me"
        spellCheck={false}
        autoComplete="off"
        aria-invalid={!parsed.ok}
        aria-describedby={`${id}-hint`}
        className="font-mono text-[13px]"
      />
      <p id={`${id}-hint`} aria-live="polite" className={parsed.ok ? "text-xs text-muted-foreground" : "text-xs text-destructive"}>
        {!parsed.ok
          ? `${parsed.error.message} (at character ${parsed.error.pos + 1})`
          : n === null
            ? "Leave empty to match every open task."
            : `${n} open task${n === 1 ? "" : "s"} match${n === 1 ? "es" : ""} now.`}
      </p>
      {refs.length > 0 && (
        <p data-query-project-hint="" className="text-xs text-muted-foreground">
          {refs.map((p) => `${p.id} = ${p.title}`).join(" · ")}
        </p>
      )}
    </div>
  );
}
