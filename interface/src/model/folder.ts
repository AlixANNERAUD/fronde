// One thread's working folder as the node lists it, kept until `forget`: the file panel and the
// paths that the chat names read the same listings.

import type { FolderListing, ThreadId } from "../protocol/generated";
import { nameOf, parentOf, workPath } from "./paths";

/** A listing, or the status of the node's refusal; 0 when the node did not answer. */
export type Listed = { listing: FolderListing } | { error: number };

export function listUrl(thread: ThreadId, path: string): string {
  return `/ws/files/${thread}?path=${encodeURIComponent(path)}`;
}

export function fileUrl(thread: ThreadId, path: string, download = false): string {
  return `/ws/files/${thread}/raw?path=${encodeURIComponent(path)}${download ? "&download=1" : ""}`;
}

async function load(url: string): Promise<Listed> {
  try {
    const response = await fetch(url);
    if (!response.ok) return { error: response.status };
    return { listing: (await response.json()) as FolderListing };
  } catch {
    return { error: 0 };
  }
}

export class Folder {
  /** The folder's path on the node, once a listing said it. */
  root: string | undefined;
  version = 0;
  private readonly listings = new Map<string, Promise<Listed>>();
  private readonly listeners = new Set<() => void>();

  constructor(readonly thread: ThreadId, private readonly ready: () => boolean = () => true) {}

  readonly subscribe = (listener: () => void) => {
    this.listeners.add(listener);
    return () => {
      this.listeners.delete(listener);
    };
  };

  list(path: string): Promise<Listed> {
    // A folder expansion or a second lookup after resolving an absolute root
    // can run before React withdraws a disconnected viewer.
    if (!this.ready()) return Promise.resolve({ error: 0 });
    let listed = this.listings.get(path);
    if (!listed) {
      listed = load(listUrl(this.thread, path)).then((result) => {
        if ("listing" in result) this.root = result.listing.root;
        return result;
      });
      this.listings.set(path, listed);
    }
    return listed;
  }

  /** The path of the file that `candidate` names, when the folder holds it. */
  async find(candidate: string, base = "", current = () => true): Promise<string | undefined> {
    if (candidate.startsWith("/") && this.root === undefined) await this.list("");
    if (!current()) return undefined;
    const path = workPath(candidate, this.root, base);
    if (path === undefined) return undefined;
    const listed = await this.list(parentOf(path));
    const found =
      "listing" in listed &&
      listed.listing.entries.some((entry) => entry.kind === "file" && entry.name === nameOf(path));
    return found ? path : undefined;
  }

  /** The folder may have changed. */
  forget(): void {
    if (this.listings.size === 0) return;
    this.listings.clear();
    this.version += 1;
    for (const listener of this.listeners) listener();
  }
}
