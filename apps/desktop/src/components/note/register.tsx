/** Detail-pane renderer for `?open=note:<id>` (registered on import): the read-only reader. */
import { ReadError } from "@/components/shared/ReadError";
import { registerDetailRenderer, type DetailRendererProps } from "@/app/detail";
import { EmptyState } from "@/components/shared/EmptyState";
import { useNoteFiles } from "@/lib/hooks";
import { ShardsGlyph } from "@/components/shared/ShardsIcon";
import { NoteFileReader } from "./NoteFileReader";

function NotePane({ id, onClose }: DetailRendererProps) {
  const files = useNoteFiles();
  const file = files.data?.find((f) => f.id === id);
  if (!file && files.error && !files.data) {
    return <ReadError compact error={files.error} what="notes" onRetry={() => void files.refetch()} />;
  }
  if (!file) {
    return files.isLoading ? null : <EmptyState compact icon={ShardsGlyph.note} tone="muted" title="Note not found" description={`${id} may have been deleted.`} />;
  }
  return <NoteFileReader path={file.path} fallback={file} onClose={onClose} />;
}

registerDetailRenderer("note", NotePane);
