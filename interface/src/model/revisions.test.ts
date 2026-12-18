import { expect, it, vi } from "vitest";
import { DraftFiles } from "./files";
import { Folder } from "./folder";
import { DraftQuotes } from "./quote";

it("publishes only the changed draft, with the new revision visible during notification", () => {
  const files = new DraftFiles(() => { throw new Error("unexpected upload"); }, () => {});
  const quotes = new DraftQuotes();
  const revisions: [string, number][] = [];
  const { subscribe, snapshot } = files;
  const stop = subscribe(() => revisions.push(["file", snapshot()]));
  quotes.subscribe(() => revisions.push(["quote", quotes.snapshot()]));

  files.add([new File(["x"], "large.txt")], 0);
  quotes.add({ text: "passage", prefix: "", suffix: "" }, 0);
  stop();
  files.clear();
  quotes.keepGeneration(0);
  quotes.remove(quotes.items[0]!.key);

  expect(revisions).toEqual([["file", 1], ["quote", 1], ["quote", 2]]);
  expect(snapshot()).toBe(2);
});

it("notifies folder readers only when a cached listing is invalidated", async () => {
  const read = vi.spyOn(globalThis, "fetch").mockImplementation(async () =>
    Response.json({ root: "/project", entries: [] }));
  try {
    const folder = new Folder(17);
    const revisions: number[] = [];
    const stop = folder.subscribe(() => revisions.push(folder.version));
    folder.forget();
    await folder.list("");
    folder.forget();
    folder.forget();
    stop();
    await folder.list("");
    folder.forget();

    expect(revisions).toEqual([1]);
    expect(folder.version).toBe(2);
  } finally {
    read.mockRestore();
  }
});
