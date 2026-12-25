/** "Manage views": every saved view with its query and count, per-view actions, and JSON export and import. */
import { ColumnsIcon, DownloadIcon, EllipsisIcon, ListIcon, TableIcon, UploadIcon, type LucideIcon } from "lucide-react";
import { ShardsGlyph } from "@/components/shared/ShardsIcon";
import { useMemo, useRef, useState } from "react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { DropdownMenu, DropdownMenuContent, DropdownMenuTrigger } from "@/components/ui/dropdown-menu";
import { Label } from "@/components/ui/label";
import { Textarea } from "@/components/ui/textarea";
import { useTasks } from "@/lib/hooks";
import { navigate, paths } from "@/lib/router";
import { savedViews, tasksForQuery, useSavedViews, type ImportResult } from "@/lib/saved-views";
import { displayQuery } from "@/lib/task-query";
import type { ViewLayout } from "@/lib/view-state";
import { openNewView } from "./dialog-store";
import { useViewQueryContext } from "./use-view-query";
import { ViewDialogs, ViewMenuItems, type ViewDialog } from "./ViewMenu";
import { useUnsaved } from "@/lib/unsaved";

const LAYOUT_ICON: Record<ViewLayout, LucideIcon> = { list: ListIcon, table: TableIcon, board: ColumnsIcon };

type Transfer = { mode: "export" | "import"; text: string; replace: boolean };

export function ManageViewsDialog({ open, onOpenChange }: { open: boolean; onOpenChange: (v: boolean) => void }) {
  const snap = useSavedViews();
  const tasks = useTasks();
  const ctx = useViewQueryContext();
  const [dialog, setDialog] = useState<ViewDialog>(null);
  const [transfer, setTransfer] = useState<Transfer | null>(null);
  const [result, setResult] = useState<ImportResult | null>(null);
  const file = useRef<HTMLInputElement>(null);
  useUnsaved("import-views", open && transfer?.mode === "import" && !result?.ok && transfer.text.trim() !== "");

  const rows = useMemo(
    () =>
      snap.views.map((v) => {
        const state = snap.store.working(v.id) ?? v.state;
        const out = tasks.data ? tasksForQuery(tasks.data, state.query, ctx.query) : null;
        return { view: v, state, count: out && out.ok ? out.tasks.length : null, modified: snap.modified.has(v.id) };
      }),
    [snap, tasks.data, ctx.query],
  );

  const startExport = () => {
    setResult(null);
    setTransfer({ mode: "export", text: savedViews.exportJson(), replace: false });
  };
  const startImport = () => {
    setResult(null);
    setTransfer({ mode: "import", text: "", replace: false });
  };
  const copy = async () => {
    try {
      await navigator.clipboard.writeText(transfer?.text ?? "");
      toast.success("Copied views JSON");
    } catch {
      toast.error("Could not copy. Select the text and copy it by hand.");
    }
  };
  const download = () => {
    try {
      const url = URL.createObjectURL(new Blob([transfer?.text ?? ""], { type: "application/json" }));
      const a = document.createElement("a");
      a.href = url;
      a.download = "shards-views.json";
      document.body.append(a);
      a.click();
      a.remove();
      setTimeout(() => URL.revokeObjectURL(url), 1000);
    } catch {
      toast.error("Could not start the download. Copy the text instead.");
    }
  };
  const runImport = () => {
    if (!transfer) return;
    const r = savedViews.importJson(transfer.text, transfer.replace ? "replace" : "merge");
    setResult(r);
    if (r.ok && r.added > 0) toast.success(`Imported ${r.added} view${r.added === 1 ? "" : "s"}`);
  };
  const onFile = async (f: File | undefined) => {
    if (!f) return;
    try {
      const text = await f.text();
      setTransfer((t) => ({ mode: "import", text, replace: t?.replace ?? false }));
      setResult(null);
    } catch {
      toast.error("Could not read that file");
    }
  };

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="max-h-[85vh] overflow-y-auto sm:max-w-2xl">
        <DialogHeader>
          <DialogTitle>
            Views <span className="ml-1 text-sm font-normal text-muted-foreground tabular-nums">{rows.length}</span>
          </DialogTitle>
          <DialogDescription>A view is a named destination in the sidebar: a filter query plus how it is shown. Views live on this device; export to move them.</DialogDescription>
        </DialogHeader>
        <div className="flex flex-wrap gap-2">
          <Button variant="outline" size="sm" onClick={() => { onOpenChange(false); openNewView(); }}>
            <ShardsGlyph.add /> New view
          </Button>
          <Button variant="outline" size="sm" onClick={startImport} aria-pressed={transfer?.mode === "import"}>
            <UploadIcon /> Import JSON
          </Button>
          <Button variant="outline" size="sm" onClick={startExport} aria-pressed={transfer?.mode === "export"} disabled={rows.length === 0}>
            <DownloadIcon /> Export JSON
          </Button>
        </div>

        {transfer && (
          <section aria-label={transfer.mode === "export" ? "Export views" : "Import views"} className="grid gap-2 rounded-lg bg-muted/50 p-3">
            <Label htmlFor="views-json">{transfer.mode === "export" ? "Views JSON" : "Paste views JSON or choose a file"}</Label>
            <Textarea
              id="views-json"
              value={transfer.text}
              readOnly={transfer.mode === "export"}
              onChange={(e) => setTransfer({ ...transfer, text: e.target.value })}
              rows={6}
              spellCheck={false}
              className="font-mono text-xs"
            />
            {transfer.mode === "export" ? (
              <div className="flex gap-2">
                <Button size="sm" variant="outline" onClick={() => void copy()}>
                  Copy
                </Button>
                <Button size="sm" variant="outline" onClick={download}>
                  Download file
                </Button>
              </div>
            ) : (
              <>
                <div className="flex flex-wrap items-center gap-2">
                  <input ref={file} type="file" accept="application/json,.json" className="sr-only" tabIndex={-1} aria-label="Views JSON file" onChange={(e) => { void onFile(e.target.files?.[0]); e.target.value = ""; }} />
                  <Button size="sm" variant="outline" onClick={() => file.current?.click()}>
                    Choose file…
                  </Button>
                  <div className="flex items-center gap-2">
                    <Checkbox id="views-replace" checked={transfer.replace} onCheckedChange={(v) => setTransfer({ ...transfer, replace: v === true })} />
                    <Label htmlFor="views-replace" className="font-normal">
                      Replace my current views
                    </Label>
                  </div>
                  <Button size="sm" className="ml-auto" disabled={!transfer.text.trim()} onClick={runImport}>
                    Import
                  </Button>
                </div>
                <div aria-live="polite" className="text-xs">
                  {result && (
                    <p className={result.ok ? "text-muted-foreground" : "text-destructive"}>
                      {result.ok ? `Imported ${result.added} view${result.added === 1 ? "" : "s"}${result.skipped ? `, skipped ${result.skipped}` : ""}.` : "Nothing imported."}
                      {result.errors.length > 0 && ` ${result.errors.join(" ")}`}
                    </p>
                  )}
                </div>
              </>
            )}
          </section>
        )}

        {rows.length === 0 ? (
          <p className="py-6 text-center text-sm text-muted-foreground">No saved views yet. Create one, or import a file from another device.</p>
        ) : (
          <ul className="grid gap-1" aria-label="Saved views">
            {rows.map(({ view, state, count, modified }) => {
              const Icon = LAYOUT_ICON[state.layout];
              return (
                <li key={view.id} data-view-manage-row={view.id} className="flex items-center gap-3 rounded-lg px-2 py-2 hover:bg-muted/60">
                  <span className="grid size-9 shrink-0 place-items-center rounded-lg bg-muted text-muted-foreground">
                    <Icon className="size-4" aria-label={`${state.layout} layout`} role="img" />
                  </span>
                  <div className="min-w-0 flex-1">
                    <a
                      href={`#${paths.view(view.id)}`}
                      onClick={() => { onOpenChange(false); navigate(paths.view(view.id)); }}
                      className="block truncate text-sm font-medium hover:underline"
                    >
                      {view.name}
                      {modified && <span className="ml-1.5 text-xs font-normal text-muted-foreground">· modified</span>}
                    </a>
                    <code className="block truncate font-mono text-xs text-muted-foreground" title={state.query || undefined}>
                      {state.query ? displayQuery(state.query, ctx.query.projects ?? []) : "No filter"}
                    </code>
                  </div>
                  <span className="shrink-0 text-xs text-muted-foreground tabular-nums">{count === null ? "" : `${count} open`}</span>
                  <DropdownMenu>
                    <DropdownMenuTrigger asChild>
                      <Button variant="ghost" size="icon-sm" aria-label={`${view.name} actions`} className="text-muted-foreground">
                        <EllipsisIcon />
                      </Button>
                    </DropdownMenuTrigger>
                    <DropdownMenuContent align="end" className="w-52">
                      <ViewMenuItems id={view.id} onDialog={setDialog} />
                    </DropdownMenuContent>
                  </DropdownMenu>
                </li>
              );
            })}
          </ul>
        )}
        <DialogFooter className="items-center sm:justify-between">
          <span className="text-xs text-muted-foreground">Use a view’s menu to rename, duplicate or move it.</span>
          <Button onClick={() => onOpenChange(false)}>Done</Button>
        </DialogFooter>
        <ViewDialogs dialog={dialog} onClose={() => setDialog(null)} />
      </DialogContent>
    </Dialog>
  );
}
