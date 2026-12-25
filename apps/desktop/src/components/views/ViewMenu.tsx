/** A saved view's "…" menu items and its rename, edit-query and delete dialogs. Shared by the sidebar, the page header and the manager. */
import { ArrowDownIcon, ArrowUpIcon, CopyIcon, PencilIcon, SlidersHorizontalIcon, Trash2Icon } from "lucide-react";
import { useState } from "react";
import { toast } from "sonner";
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
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { DropdownMenuItem, DropdownMenuSeparator } from "@/components/ui/dropdown-menu";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { parseQuery } from "@/lib/task-query";
import { cleanViewName, savedViews, useSavedViews } from "@/lib/saved-views";
import { QueryField } from "./QueryField";
import { useUnsaved } from "@/lib/unsaved";

export type ViewDialog =
  | { kind: "rename" | "delete"; id: string }
  /** `saved` edits the stored snapshot; `working` edits what is on screen and marks the view modified. */
  | { kind: "query"; id: string; target: "saved" | "working" }
  | null;

export function ViewMenuItems({ id, onDialog }: { id: string; onDialog: (d: ViewDialog) => void }) {
  const { views, byId } = useSavedViews();
  const view = byId.get(id);
  const index = views.findIndex((v) => v.id === id);
  if (!view) return null;
  return (
    <>
      <DropdownMenuItem onSelect={() => onDialog({ kind: "rename", id })} className="gap-2">
        <PencilIcon /> Rename…
      </DropdownMenuItem>
      <DropdownMenuItem
        onSelect={() => {
          const copy = savedViews.duplicate(id);
          if (copy) toast.success(`Duplicated “${view.name}”`);
          else toast.error("Could not duplicate this view");
        }}
        className="gap-2"
      >
        <CopyIcon /> Duplicate
      </DropdownMenuItem>
      <DropdownMenuItem onSelect={() => onDialog({ kind: "query", id, target: "saved" })} className="gap-2">
        <SlidersHorizontalIcon /> Edit query…
      </DropdownMenuItem>
      <DropdownMenuSeparator />
      <DropdownMenuItem disabled={index <= 0} onSelect={() => savedViews.move(id, -1)} className="gap-2">
        <ArrowUpIcon /> Move up
      </DropdownMenuItem>
      <DropdownMenuItem disabled={index < 0 || index >= views.length - 1} onSelect={() => savedViews.move(id, 1)} className="gap-2">
        <ArrowDownIcon /> Move down
      </DropdownMenuItem>
      <DropdownMenuSeparator />
      <DropdownMenuItem variant="destructive" onSelect={() => onDialog({ kind: "delete", id })} className="gap-2">
        <Trash2Icon /> Delete view…
      </DropdownMenuItem>
    </>
  );
}

export function ViewDialogs({ dialog, onClose, onDeleted }: { dialog: ViewDialog; onClose: () => void; onDeleted?: (id: string) => void }) {
  return (
    <>
      <RenameViewDialog id={dialog?.kind === "rename" ? dialog.id : null} onClose={onClose} />
      <EditQueryDialog target={dialog?.kind === "query" ? dialog : null} onClose={onClose} />
      <DeleteViewDialog id={dialog?.kind === "delete" ? dialog.id : null} onClose={onClose} onDeleted={onDeleted} />
    </>
  );
}

function RenameViewDialog({ id, onClose }: { id: string | null; onClose: () => void }) {
  const { byId } = useSavedViews();
  const name = id ? (byId.get(id)?.name ?? "") : "";
  const [draft, setDraft] = useState<{ for: string | null; text: string }>({ for: null, text: "" });
  const text = draft.for === id ? draft.text : name;
  const clean = cleanViewName(text);
  useUnsaved("rename-view", !!id && text.trim() !== name);
  const close = () => {
    setDraft({ for: null, text: "" });
    onClose();
  };
  return (
    <Dialog open={!!id} onOpenChange={(o) => !o && close()}>
      <DialogContent className="sm:max-w-md">
        <form
          onSubmit={(e) => {
            e.preventDefault();
            if (id && clean) savedViews.rename(id, clean);
            close();
          }}
        >
          <DialogHeader>
            <DialogTitle>Rename view</DialogTitle>
            <DialogDescription>The name shows in the sidebar and the command menu.</DialogDescription>
          </DialogHeader>
          <div className="my-4 grid gap-1.5">
            <Label htmlFor="rename-view-name">View name</Label>
            <Input id="rename-view-name" autoFocus value={text} onChange={(e) => setDraft({ for: id, text: e.target.value })} />
          </div>
          <DialogFooter>
            <Button type="button" variant="ghost" onClick={close}>
              Cancel
            </Button>
            <Button type="submit" disabled={!clean}>
              Rename
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}

function EditQueryDialog({ target, onClose }: { target: Extract<ViewDialog, { kind: "query" }> | null; onClose: () => void }) {
  const { byId, store } = useSavedViews();
  const view = target ? byId.get(target.id) : undefined;
  const start = target && view ? (target.target === "working" ? (store.working(target.id)?.query ?? view.state.query) : view.state.query) : "";
  const [draft, setDraft] = useState<{ for: string | null; text: string }>({ for: null, text: "" });
  const key = target ? `${target.id}:${target.target}` : null;
  const text = draft.for === key ? draft.text : start;
  const valid = parseQuery(text).ok;
  useUnsaved("edit-query", !!target && !!view && text.trim() !== start.trim());
  const close = () => {
    setDraft({ for: null, text: "" });
    onClose();
  };
  return (
    <Dialog open={!!target && !!view} onOpenChange={(o) => !o && close()}>
      <DialogContent className="sm:max-w-lg">
        <form
          onSubmit={(e) => {
            e.preventDefault();
            if (!target || !valid) return;
            store.setQuery(target.id, text, target.target);
            close();
          }}
        >
          <DialogHeader>
            <DialogTitle>Edit query{view ? ` · ${view.name}` : ""}</DialogTitle>
            <DialogDescription>
              {target?.target === "working" ? "Changes what you see now. Update view saves it." : "Changes the saved view."}
            </DialogDescription>
          </DialogHeader>
          <div className="my-4">
            <QueryField autoFocus value={text} onChange={(v) => setDraft({ for: key, text: v })} />
          </div>
          <DialogFooter>
            <Button type="button" variant="ghost" onClick={close}>
              Cancel
            </Button>
            <Button type="submit" disabled={!valid}>
              Save query
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}

function DeleteViewDialog({ id, onClose, onDeleted }: { id: string | null; onClose: () => void; onDeleted?: (id: string) => void }) {
  const { byId } = useSavedViews();
  const name = id ? byId.get(id)?.name : undefined;
  return (
    <AlertDialog open={!!id} onOpenChange={(o) => !o && onClose()}>
      <AlertDialogContent>
        <AlertDialogHeader>
          <AlertDialogTitle>Delete “{name ?? "view"}”?</AlertDialogTitle>
          <AlertDialogDescription>The view is removed from this device. Your tasks are never changed.</AlertDialogDescription>
        </AlertDialogHeader>
        <AlertDialogFooter>
          <AlertDialogCancel>Cancel</AlertDialogCancel>
          <AlertDialogAction
            variant="destructive"
            onClick={() => {
              const gone = id;
              onClose();
              if (gone && savedViews.remove(gone)) {
                toast.success(`Deleted “${name ?? "view"}”`);
                onDeleted?.(gone);
              }
            }}
          >
            Delete
          </AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  );
}
