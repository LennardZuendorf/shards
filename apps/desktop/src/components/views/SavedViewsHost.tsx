/** Renders the saved-views dialogs the stores ask for (sidebar "+ New view", palette, header). Mount once in the shell. */
import { closeSavedViewsDialog, useSavedViewsDialog } from "./dialog-store";
import { ManageViewsDialog } from "./ManageViewsDialog";
import { NewViewDialog } from "./NewViewDialog";

export function SavedViewsHost() {
  const d = useSavedViewsDialog();
  return (
    <>
      <NewViewDialog key={`new-${d.nonce}`} open={d.kind === "new"} fromCurrent={d.kind === "new" && d.fromCurrent} onOpenChange={(o) => !o && closeSavedViewsDialog()} />
      <ManageViewsDialog key={`manage-${d.nonce}`} open={d.kind === "manage"} onOpenChange={(o) => !o && closeSavedViewsDialog()} />
    </>
  );
}
