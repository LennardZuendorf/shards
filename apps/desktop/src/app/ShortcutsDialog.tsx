import { Kbd } from "@/components/shared/Kbd";
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { useHotkeyList } from "@/lib/hotkeys";
import { shortcutsStore } from "./ui-store";

/** `?` — every registered shortcut with a description, grouped. */
export function ShortcutsDialog() {
  const open = shortcutsStore.use();
  const list = useHotkeyList();
  // One row per action: an action bound to two keys shows both.
  const groups = new Map<string, Map<string, string[]>>();
  for (const h of list) {
    const g = h.group ?? "General";
    const items = groups.get(g) ?? new Map<string, string[]>();
    const description = h.description ?? "";
    items.set(description, [...(items.get(description) ?? []), h.keys]);
    groups.set(g, items);
  }
  return (
    <Dialog open={open} onOpenChange={shortcutsStore.set}>
      <DialogContent className="sm:max-w-lg">
        <DialogHeader>
          <DialogTitle>Keyboard shortcuts</DialogTitle>
          <DialogDescription>Shards is built to be driven from the keyboard.</DialogDescription>
        </DialogHeader>
        <div data-shortcuts="" role="region" aria-label="Shortcut list" tabIndex={0} className="grid max-h-[60vh] gap-5 overflow-y-auto pr-1 focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-ring sm:grid-cols-2">
          {[...groups.entries()].map(([g, items]) => (
            <section key={g}>
              <h3 className="mb-1.5 text-xs font-semibold tracking-wide text-muted-foreground uppercase">{g}</h3>
              <ul className="space-y-1">
                {[...items].map(([description, keys]) => (
                  <li key={description} className="flex items-center justify-between gap-3 text-sm">
                    <span className="text-foreground/90">{description}</span>
                    <span className="inline-flex shrink-0 items-center gap-2">
                      {keys.map((k) => (
                        <Kbd key={k} keys={k} />
                      ))}
                    </span>
                  </li>
                ))}
              </ul>
            </section>
          ))}
        </div>
      </DialogContent>
    </Dialog>
  );
}
