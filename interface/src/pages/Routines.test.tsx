import { act, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import { App } from "../App";
import { Routines } from "../components/Routines";
import { FakeSocket } from "../test-socket";

const base = { title: "Rapprochement", left: "Paiements", right: "Justificatifs" };
const routines = [
  { ...base, revision: "new", version: 2, matching: "ignore_ascii_case" },
  { ...base, revision: "old", version: 1, matching: "exact" },
];

function open(preview: (request: RequestInit) => Promise<Response>) {
  FakeSocket.install();
  vi.stubGlobal("fetch", vi.fn(async (path: string, init?: RequestInit) => {
    if (path === "/auth/settings") return Response.json({
      accounts: [], schedules: [], password: { change: false }, restart_needed: false, routines,
    });
    expect(path).toBe("/auth/settings/routines/preview");
    expect(init?.method).toBe("POST");
    return preview(init!);
  }));
  history.pushState(null, "", "/settings");
  render(<App />);
  return screen.findByRole("region", { name: "Routines" });
}

afterEach(() => vi.unstubAllGlobals());

it("lets the owner pick an immutable revision and never reuses a list or an approval", async () => {
  const calls: unknown[] = [];
  const section = within(await open(async request => {
    calls.push(JSON.parse(request.body as string));
    return Response.json({
      matched: [[1, 1]], left_only: [2], right_only: [], ambiguous_left: [], ambiguous_right: [],
    });
  }));
  const user = userEvent.setup();
  const select = section.getByRole("combobox");
  expect((select as HTMLSelectElement).value).toBe("new");
  expect(section.getByRole("button", { name: "Simuler" }).hasAttribute("disabled")).toBe(true);
  await user.selectOptions(select, "old");
  await user.type(section.getByLabelText("Paiements"), "A{Enter}B");
  await user.type(section.getByLabelText("Justificatifs"), "A");
  expect(calls).toEqual([]);
  await user.click(section.getByRole("button", { name: "Simuler" }));
  expect(calls).toEqual([{ revision: "old", left: ["A", "B"], right: ["A"] }]);
  expect((await section.findByRole("status")).textContent).toContain("Paiements : 2");
  await user.selectOptions(select, "new");
  expect(section.queryByRole("status")).toBeNull();
  expect((section.getByLabelText("Paiements") as HTMLTextAreaElement).value).toBe("");
  expect((section.getByLabelText("Justificatifs") as HTMLTextAreaElement).value).toBe("");
});

it("ignores a late result for another revision and never echoes a refusal body", async () => {
  let finish!: (response: Response) => void;
  let calls = 0;
  const section = within(await open(async () => {
    if (++calls === 1) return new Promise<Response>(resolve => { finish = resolve; });
    return new Response("sensitive body", { status: 404 });
  }));
  const user = userEvent.setup();
  const run = async () => {
    await user.type(section.getByLabelText("Paiements"), "a");
    await user.type(section.getByLabelText("Justificatifs"), "a");
    await user.click(section.getByRole("button", { name: "Simuler" }));
  };
  await run();
  await user.selectOptions(section.getByRole("combobox"), "old");
  await act(async () => finish(Response.json({
    matched: [[1, 1]], left_only: [], right_only: [], ambiguous_left: [], ambiguous_right: [],
  })));
  expect(section.queryByRole("status")).toBeNull();
  await run();
  expect((await section.findByRole("alert")).textContent).not.toContain("sensitive body");
});

it("keeps English labels and refuses oversized input without repeating the server's text", async () => {
  const post = vi.fn(async () => new Response("sensitive body", { status: 413 }));
  vi.stubGlobal("fetch", post);
  render(<Routines language="en" versions={[{ ...base, revision: "v1", version: 1, matching: "exact" }]} />);
  const user = userEvent.setup();
  await user.type(screen.getByLabelText("Paiements"), "A{Enter}");
  await user.type(screen.getByLabelText("Justificatifs"), "A");
  await user.click(screen.getByRole("button", { name: "Preview" }));
  const alert = await screen.findByRole("alert");
  expect(alert.textContent).toContain("Check both lists");
  expect(alert.textContent).not.toContain("sensitive body");
  expect(post).toHaveBeenCalledWith("/auth/settings/routines/preview", expect.objectContaining({
    redirect: "error", body: JSON.stringify({ revision: "v1", left: ["A"], right: ["A"] }),
  }));
});

it("keeps the initial version and typed references when settings refresh", async () => {
  const first = { ...base, revision: "v1", version: 1, matching: "exact" as const };
  const second = { ...first, revision: "v2", version: 2, matching: "ignore_ascii_case" as const };
  const { rerender } = render(<Routines versions={[first]} />);
  const user = userEvent.setup();
  await user.type(screen.getByLabelText("Paiements"), "A");
  rerender(<Routines versions={[second, first]} />);
  expect((screen.getByRole("combobox") as HTMLSelectElement).value).toBe("v1");
  expect((screen.getByLabelText("Paiements") as HTMLTextAreaElement).value).toBe("A");
});

it("shows routines in My profile and follows the selected interface language", async () => {
  const section = within(await open(async () => { throw new Error("no preview requested"); }));
  const user = userEvent.setup();
  expect(section.getByRole("button", { name: "Simuler" })).toBeDefined();
  try {
    await user.selectOptions(screen.getByRole("combobox", { name: "Langue de l’interface" }), "en");
    expect(section.getByRole("button", { name: "Preview" })).toBeDefined();
    await user.click(screen.getByRole("link", { name: "Administration" }));
    expect(screen.queryByRole("region", { name: "Routines" })).toBeNull();
    await user.click(screen.getByRole("link", { name: "My profile" }));
    expect(within(await screen.findByRole("region", { name: "Routines" })).getByRole("button", { name: "Preview" })).toBeDefined();
  } finally {
    localStorage.removeItem("fronde.ui.language");
  }
});
