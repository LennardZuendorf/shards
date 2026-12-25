/** "Add project" dialog: creates a `type: project` note (with an optional shard icon), then opens it. */
import { useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { ORDER_STEP } from "@/components/task/model";
import { ShardPicker } from "@/components/shared/ShardPicker";
import { hostProjectUpdate, noteNew } from "@/lib/api";
import { qk } from "@/lib/query";
import { navigate, paths } from "@/lib/router";
import type { ProjectIcon } from "@/lib/shards-icons";
import type { Project } from "@/lib/types";
import { useUnsaved } from "@/lib/unsaved";

export function AddProjectDialog({ open, onOpenChange }: { open: boolean; onOpenChange: (v: boolean) => void }) {
  const [title, setTitle] = useState("");
  const [icon, setIcon] = useState<ProjectIcon | null>(null);
  const [busy, setBusy] = useState(false);
  const client = useQueryClient();
  useUnsaved("add-project", open && title.trim() !== "");
  const submit = async () => {
    const t = title.trim();
    if (!t) return;
    setBusy(true);
    try {
      const note = await noteNew({ title: t, note_type: "project" });
      // The icon and the sidebar `order` are frontmatter keys, so they land as two more writes.
      // Neither may lose the new project: a host without `host_project_update` keeps the default shard.
      if (icon) await hostProjectUpdate(note.id, { icon }).catch(() => {});
      // A ranked sidebar sorts unranked rows last, so a new project lands at the bottom of a
      // list somebody has already dragged; an unranked list keeps the host's title order. Only a
      // fully ranked list is extended — with an unranked (or note-less) row present, a fresh
      // number would push the new project above it instead of below.
      const rows = client.getQueryData<Project[]>(qk.host.projects) ?? [];
      const orders = rows.map((p) => p.order);
      if (rows.length > 0 && orders.every((o) => typeof o === "number" && Number.isFinite(o))) {
        await hostProjectUpdate(note.id, { order: Math.max(...(orders as number[])) + ORDER_STEP }).catch(() => {});
      }
      await client.invalidateQueries({ queryKey: qk.host.projects });
      toast.success(`Project “${t}” created`);
      onOpenChange(false);
      setTitle("");
      setIcon(null);
      navigate(paths.project(note.id));
    } catch (e) {
      toast.error((e as Error).message);
    } finally {
      setBusy(false);
    }
  };
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="sm:max-w-md">
        <DialogHeader>
          <DialogTitle>Add project</DialogTitle>
          <DialogDescription>Projects are notes with type “project” in your vault.</DialogDescription>
        </DialogHeader>
        <Input
          autoFocus
          placeholder="Project name"
          value={title}
          onChange={(e) => setTitle(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter") {
              e.preventDefault();
              void submit();
            }
          }}
        />
        <ShardPicker value={icon} onChange={setIcon} label="Icon" />
        <DialogFooter>
          <Button variant="ghost" onClick={() => onOpenChange(false)}>
            Cancel
          </Button>
          <Button onClick={() => void submit()} disabled={!title.trim() || busy}>
            Add project
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
