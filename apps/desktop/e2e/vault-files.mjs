/**
 * The vault reader the workflows confirm against: which paths are the document(s) naming an id.
 *
 * The vault holds more than documents. Every mutating verb holds `tasks/.locks/<id>.lock` for the
 * duration of its write (`src/storage/lock.rs`), and that lock path names the id too, so a reader
 * that counts paths *containing* the id sees two files while a write is in flight. That is how
 * run 46239889775 failed on `main`:
 *
 *     error: the vault has 2 files naming t-1B5P, not one:
 *       tasks/open/t-1B5P.md, tasks/.locks/t-1B5P.lock
 *
 * The contract stated on the call site was always "the one Markdown file under the vault that
 * names `id`". A lock is not a document: it is held for the length of someone else's write, it
 * carries no frontmatter, and it never survives that write. Hidden directories and anything that
 * is not `.md` are therefore not candidates.
 *
 * The duplicate check keeps its teeth: two task files carrying one id — the case the assertion
 * exists for — are two `.md` paths and both come back, so the caller still refuses them.
 */
export function documentsNaming(paths, id) {
  return paths
    .map(String)
    .filter((p) => p.endsWith(".md"))
    .filter((p) => !p.split(/[\\/]/).some((segment) => segment.startsWith(".")))
    .filter((p) => p.split(/[\\/]/).some((segment) => segment.includes(id)));
}
