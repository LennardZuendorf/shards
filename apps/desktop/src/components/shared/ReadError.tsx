import { CloudOffIcon, RotateCwIcon, ShieldAlertIcon, TriangleAlertIcon } from "lucide-react";
import { Button } from "@/components/ui/button";
import { explainError } from "@/lib/errors";
import { paths } from "@/lib/router";
import { EmptyState } from "./EmptyState";

/** A failed read: a plain-words title and next step, the raw message below. */
export function ReadError({ error, what, onRetry, compact, className }: { error: unknown; what: string; onRetry: () => void; compact?: boolean; className?: string }) {
  const x = explainError(error, what);
  return (
    <EmptyState
      icon={x.kind === "offline" ? CloudOffIcon : x.kind === "forbidden" ? ShieldAlertIcon : TriangleAlertIcon}
      tone="muted"
      compact={compact}
      className={className}
      title={x.title}
      description={
        <>
          <span className="block">{x.hint}</span>
          {x.raw !== x.hint && <code className="mt-2 block font-mono text-xs break-words text-muted-foreground">{x.raw}</code>}
        </>
      }
      action={
        x.kind === "disabled" ? (
          <Button asChild variant="outline" size="sm">
            <a href={`#${paths.settings()}`}>Open Settings</a>
          </Button>
        ) : (
          <Button variant="outline" size="sm" onClick={onRetry}>
            <RotateCwIcon /> Retry
          </Button>
        )
      }
    />
  );
}
