/**
 * The desktop webview offers browser actions (Back, Reload) on right-click. Keep its native
 * menu only where it helps: in text fields and on selected text.
 */
const EDITABLE =
  "textarea, [contenteditable=''], [contenteditable='true'], input:not([type='checkbox'], [type='radio'], [type='button'], [type='submit'], [type='reset'], [type='range'], [type='color'], [type='file'])";

export function keepsContextMenu(target: EventTarget | null, selection: string): boolean {
  return selection !== "" || (target instanceof Element && !!target.closest(EDITABLE));
}

/**
 * Listens in the bubble phase: the app's own menus skip an event that is already
 * default-prevented, so this must run after them.
 */
export function installContextMenuGuard(doc: Document = document): () => void {
  const onMenu = (e: Event) => {
    if (!keepsContextMenu(e.target, doc.getSelection()?.toString() ?? "")) e.preventDefault();
  };
  doc.addEventListener("contextmenu", onMenu);
  return () => doc.removeEventListener("contextmenu", onMenu);
}
