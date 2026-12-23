import { Directory, File, Inode, OpenDirectory, wasi } from '@bjorn3/browser_wasi_shim';

/** The shim rebuilds a directory's whole entry list for each entry it returns. Listing once per
 *  scan keeps a walk linear; without it, 5,000 tasks take seconds. */
const listings = new WeakMap<OpenDirectory, [string, Inode][]>();
const readOne = OpenDirectory.prototype.fd_readdir_single;
OpenDirectory.prototype.fd_readdir_single = function (cookie: bigint) {
  if (cookie < 2n) {
    listings.delete(this);
    return readOne.call(this, cookie);
  }
  let entries = listings.get(this);
  if (!entries) listings.set(this, (entries = [...this.dir.contents]));
  const entry = entries[Number(cookie) - 2];
  if (!entry) return { ret: 0, dirent: null };
  return { ret: 0, dirent: new wasi.Dirent(cookie + 1n, entry[1].ino, entry[0], entry[1].stat().filetype) };
};

export interface Changes {
  written: [path: string, body: Uint8Array][];
  removed: string[];
}

/**
 * The vault as the core sees it. Stored files are read-only, and the core replaces a file by
 * renaming a new one over it, so a changed path always holds a different object.
 */
export class MemoryVault {
  readonly root = new Directory(new Map());
  private stored = new Map<string, File>();

  constructor(files: Iterable<[path: string, body: Uint8Array]>) {
    for (const [path, body] of files) this.write(path, body);
    this.stored = this.files();
  }

  private folder(parts: string[]): Directory {
    let dir = this.root;
    for (const part of parts) {
      let next = dir.contents.get(part);
      if (!(next instanceof Directory)) {
        next = new Directory(new Map());
        dir.contents.set(part, next);
      }
      dir = next as Directory;
    }
    return dir;
  }

  write(path: string, body: Uint8Array): void {
    const parts = path.split('/');
    const name = parts.pop() as string;
    this.folder(parts).contents.set(name, new File(body, { readonly: true }));
  }

  remove(path: string): void {
    const parts = path.split('/');
    const name = parts.pop() as string;
    this.folder(parts).contents.delete(name);
  }

  has(path: string): boolean {
    let entry: Inode | undefined = this.root;
    for (const part of path.split('/')) entry = entry instanceof Directory ? entry.contents.get(part) : undefined;
    return entry instanceof File;
  }

  /** Every file the hub keeps. The vault trash and lock files are dropped from memory here: a
   *  hub has nobody to empty the one, and no lock outlives a call. */
  private files(): Map<string, File> {
    const found = new Map<string, File>();
    const visit = (dir: Directory, prefix: string) => {
      for (const [name, entry] of dir.contents) {
        const path = prefix + name;
        if (path === '.shards/trash' || name === '.locks' || (path.startsWith('.shards/') && name.endsWith('.lock'))) dir.contents.delete(name);
        else if (entry instanceof Directory) visit(entry, `${path}/`);
        else if (entry instanceof File) found.set(path, entry);
      }
    };
    visit(this.root, '');
    return found;
  }

  /** What changed since the last commit. `commit` runs after the changes are stored. */
  changes(): Changes & { commit(): void } {
    const now = this.files();
    const written: Changes['written'] = [];
    for (const [path, file] of now) if (this.stored.get(path) !== file) written.push([path, file.data]);
    const removed = [...this.stored.keys()].filter((path) => !now.has(path));
    return {
      written,
      removed,
      commit: () => {
        for (const [path] of written) (now.get(path) as File).readonly = true;
        this.stored = now;
      },
    };
  }
}
