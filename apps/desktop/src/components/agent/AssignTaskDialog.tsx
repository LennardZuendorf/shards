/** "Assign task to …": pick an open task (or create one) and make the identity its owner. */
import { toast } from "sonner";
import { Dialog, DialogContent, DialogDescription, DialogTitle } from "@/components/ui/dialog";
import { Button } from "@/components/ui/button";
import { taskHandoff } from "./handoff";
import { ShardsGlyph } from "@/components/shared/ShardsIcon";
import { useMemo, useState } from "react";
import { openQuickAdd } from "@/app/quickadd-store";
import { MemberAvatar } from "@/components/shared/Avatar";
import { DueChip } from "@/components/shared/DueChip";
import { PriorityFlag } from "@/components/shared/PriorityFlag";
import { Command, CommandDialog, CommandEmpty, CommandGroup, CommandInput, CommandItem, CommandList } from "@/components/ui/command";
import { useHostStatus, useMemberMap, useProjects, useTasks } from "@/lib/hooks";
import { priorityRank } from "@/lib/priority";
import { useUpdateTask } from "@/lib/query";
import type { Member } from "@/lib/types";

export function AssignTaskDialog({ member, open, onOpenChange, onSetup }: { member: Member | null; open: boolean; onOpenChange: (o: boolean) => void; onSetup: (member: Member) => void }) {
  const [assigned, setAssigned] = useState<{ member: Member; id: string; vault: string | undefined } | null>(null);
  const tasks = useTasks();
  const vault = useHostStatus().data?.vault;
  const projects = useProjects().data ?? [];
  const members = useMemberMap();
  // The dialog clears `member` on close, before the mutation's success toast runs: keep the
  // last assignee's name in state (adjusted during render, never cleared).
  const memberName = member ? member.name || member.id : null;
  const [name, setName] = useState("");
  if (memberName !== null && memberName !== name) setName(memberName);
  const update = useUpdateTask({ undoable: true, message: (t) => `Assigned “${t.title}” to ${name}` });
  const candidates = useMemo(
    () =>
      (tasks.data ?? [])
        .filter((t) => t.status === "open" && t.owner !== member?.id)
        .sort((a, b) => Number(!!a.owner) - Number(!!b.owner) || priorityRank(a.priority) - priorityRank(b.priority)),
    [tasks.data, member?.id],
  );
  if (!member) return assigned ? (
    // Non-modal, so the assignment's Undo toast stays clickable. Focus returning to the page as
    // the picker closes must not dismiss it.
    <Dialog open modal={false} onOpenChange={(o) => !o && setAssigned(null)}>
      <DialogContent data-nonmodal="" onFocusOutside={(e) => e.preventDefault()}>
        <DialogTitle>Assigned to {assigned.member.name}</DialogTitle>
        {assigned.vault ? <>
          <DialogDescription>Assigned in this vault. Open your AI app to start.</DialogDescription>
          <div className="flex gap-2">
            <Button size="sm" onClick={() => void navigator.clipboard.writeText(taskHandoff(assigned.member.id, assigned.id, assigned.vault)).then(() => toast.success("Copied"), () => toast.error("Couldn’t copy"))}>Copy handoff</Button>
            {vault === assigned.vault && <Button size="sm" variant="outline" onClick={() => { onSetup(assigned.member); setAssigned(null); }}>Set up agent</Button>}
          </div>
        </> : <>
          <DialogDescription>The assignment was saved, but its vault could not be identified. Open the agent’s queue in the original vault to continue.</DialogDescription>
          <Button size="sm" variant="outline" onClick={() => setAssigned(null)}>Close</Button>
        </>}
      </DialogContent>
    </Dialog>
  ) : null;
  const projectTitle = (id: string | null) => (id ? (projects.find((p) => p.id === id)?.title ?? id) : null);
  return (
    <CommandDialog open={open} onOpenChange={onOpenChange} title={`Assign a task to ${member.name}`} description="Pick an open task to hand over.">
      <Command>
      <CommandInput placeholder={`Assign to ${member.name}…`} />
      <CommandList>
        <CommandEmpty>No open tasks match.</CommandEmpty>
        <CommandGroup>
          <CommandItem
            value="__new__ create new task"
            onSelect={() => {
              onOpenChange(false);
              openQuickAdd({ owner: member.id });
            }}
          >
            <ShardsGlyph.add className="text-foreground" /> New task for {member.name}…
          </CommandItem>
        </CommandGroup>
        <CommandGroup heading="Open tasks">
          {candidates.map((t) => (
            <CommandItem
              key={t.id}
              value={`${t.title} ${t.id} ${projectTitle(t.project) ?? ""}`}
              onSelect={() => {
                update.mutate({ task: t, args: { owner: member.id } }, { onSuccess: (result) => { if (result.owner === member.id && member.kind === "agent") setAssigned({ member, id: t.id, vault }); } });
                onOpenChange(false);
              }}
            >
              <PriorityFlag priority={t.priority} className="w-3.5" />
              <span className="min-w-0 flex-1 truncate">{t.title}</span>
              <DueChip inactive={t.status === "done" || t.status === "cancelled"} due={t.due} />
              {projectTitle(t.project) && <span className="max-w-28 truncate text-xs text-muted-foreground">{projectTitle(t.project)}</span>}
              {t.owner ? <MemberAvatar id={t.owner} size="xs" tooltip /> : <span className="text-xs text-muted-foreground">unassigned</span>}
              <span className="sr-only">{members.get(t.owner ?? "")?.name}</span>
            </CommandItem>
          ))}
        </CommandGroup>
      </CommandList>
      </Command>
    </CommandDialog>
  );
}
