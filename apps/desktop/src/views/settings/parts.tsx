import type { IconComponent } from "@/components/shared/ShardsIcon";
/** Shared layout for the Settings sections: a titled card and its label/value rows. */
import { CopyIcon } from "lucide-react";
import type { ReactNode } from "react";
import { toast } from "sonner";
import { copied } from "@/lib/copy";
import { cn } from "@/lib/utils";

function copy(text: string) {
  void navigator.clipboard?.writeText(text).then(() => toast.success(copied()));
}

export function Section({ id, title, icon: Icon, description, children }: { id: string; title: string; icon: IconComponent; description?: string; children: ReactNode }) {
  return (
    <section id={`settings-${id}`} tabIndex={-1} className="scroll-mt-6">
      <div className="mb-3 flex items-center gap-2">
        <Icon className="size-4 text-muted-foreground" />
        <h2 className="text-[15px] font-semibold tracking-tight">{title}</h2>
      </div>
      {description && <p className="-mt-2 mb-3 text-[13px] text-muted-foreground">{description}</p>}
      <div className="@container overflow-hidden rounded-xl border bg-card">{children}</div>
    </section>
  );
}

export function Row({ label, children, mono, copyValue }: { label: string; children: ReactNode; mono?: boolean; copyValue?: string | null }) {
  return (
    <div className="flex min-h-11 items-center gap-3 border-b px-4 py-2 last:border-b-0 @lg:gap-4">
      <div className="w-24 shrink-0 text-[13px] text-muted-foreground @lg:w-36">{label}</div>
      {/* Paths truncate (full value in the tooltip and the copy button); prose wraps. */}
      <div
        className={cn("min-w-0 flex-1 text-[13px]", mono ? "truncate font-mono text-[12.5px]" : "break-words")}
        title={typeof children === "string" ? children : (copyValue ?? undefined)}
      >
        {children}
      </div>
      {copyValue && (
        <button type="button" aria-label={`Copy ${label}`} onClick={() => copy(copyValue)} className="rounded p-1 text-muted-foreground hover:bg-muted hover:text-foreground">
          <CopyIcon className="size-3.5" />
        </button>
      )}
    </div>
  );
}
