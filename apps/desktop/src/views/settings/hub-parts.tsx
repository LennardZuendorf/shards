import type { ReactNode } from "react";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { cn } from "@/lib/utils";

export function HubPanel({ title, description, action, children }: {
  title: string; description?: string; action?: ReactNode; children?: ReactNode;
}) {
  return (
    <section className="@container overflow-hidden rounded-xl border bg-card">
      <div className="flex flex-wrap items-center justify-between gap-3 border-b px-4 py-3 last:border-b-0">
        <div className="min-w-0">
          <h3 className="text-sm font-semibold">{title}</h3>
          {description && <p className="mt-1 break-words text-xs text-muted-foreground">{description}</p>}
        </div>
        {action}
      </div>
      {children}
    </section>
  );
}

export function HubDialog({ title, description, busy, onClose, children }: {
  title: string; description: string; busy?: boolean; onClose: () => void; children: ReactNode;
}) {
  return (
    <Dialog open onOpenChange={(open) => { if (!open && !busy) onClose(); }}>
      <DialogContent showCloseButton={!busy} className="max-h-[calc(100dvh-2rem)] overflow-y-auto sm:max-w-md">
        <DialogHeader>
          <DialogTitle>{title}</DialogTitle>
          <DialogDescription>{description}</DialogDescription>
        </DialogHeader>
        {children}
      </DialogContent>
    </Dialog>
  );
}

export function HubDialogActions({ children, onCancel, disabled }: { children: ReactNode; onCancel: () => void; disabled?: boolean }) {
  return (
    <DialogFooter className="mt-4">
      <Button type="button" variant="outline" onClick={onCancel} disabled={disabled}>Cancel</Button>
      {children}
    </DialogFooter>
  );
}

export function HubField({ label, children }: { label: string; children: ReactNode }) {
  return <label className="grid gap-1.5 text-sm">{label}{children}</label>;
}

export function AdminSecret() {
  return (
    <HubField label="Server admin secret">
      <Input name="admin_secret" type="password" autoComplete="off" spellCheck={false} required />
    </HubField>
  );
}

export function HubFeedback({ children, error }: { children: ReactNode; error?: boolean }) {
  if (!children) return null;
  return (
    <p role={error ? "alert" : "status"} className={cn("text-xs", error ? "text-destructive" : "text-muted-foreground")}>
      {children}
    </p>
  );
}
