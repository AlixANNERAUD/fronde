import { expect, it } from "vitest";
import { pasteFiles } from "./files";

it("pastes files when the text gives only their names or paths", () => {
  const files = [{ name: "a.txt" }, { name: "b.txt" }];
  expect(pasteFiles([], "")).toBe(false);
  expect(pasteFiles(files, "")).toBe(true);
  expect(pasteFiles(files, "a.txt\r\n\r\n/home/user/b.txt\n")).toBe(true);
  expect(pasteFiles([{ name: "a.txt " }], "/home/user/a.txt ")).toBe(true);
  expect(pasteFiles(files, "Here is the report\na.txt")).toBe(false);
  expect(pasteFiles(files, "a.txt and b.txt are ready")).toBe(false);
  expect(pasteFiles(files, "Voir a.txt")).toBe(false);
  expect(pasteFiles(files, "data.txt")).toBe(false);
  expect(pasteFiles(files, "Voir /home/user/a.txt")).toBe(false);
  expect(pasteFiles(files, "Voici C:\\Users\\user\\a.txt")).toBe(false);
  expect(pasteFiles(files, "C:\\Users\\user\\a.txt")).toBe(true);
  expect(pasteFiles([{ name: "my file.txt" }], "file:///home/user/my%20file.txt")).toBe(true);
});
