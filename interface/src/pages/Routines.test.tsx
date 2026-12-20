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
  const receipt = await section.findByRole("status");
  expect(receipt.textContent).toContain("Simulation uniquement");
  expect(receipt.textContent).toContain("Rapprochement · v1");
  expect(receipt.textContent).toContain("Seule la règle a été approuvée.");
  expect(receipt.textContent).toContain("Aucune modification n’a été appliquée ni vérifiée.");
  expect(receipt.textContent).toContain("Correspondances uniques : 1");
  expect(receipt.textContent).toContain("Lignes à examiner : 1");
  expect(receipt.textContent).not.toContain("1 ↔ 1");
  const summary = section.getByText("Numéros de ligne");
  expect(summary.closest("details")?.open).toBe(false);
  await user.click(summary);
  expect(summary.closest("details")?.open).toBe(true);
  expect(section.getByText(/Paiements : 2/)).toBeDefined();
  expect(section.getByText("1 ↔ 1")).toBeDefined();
  expect(calls).toHaveLength(1);
  await user.selectOptions(select, "new");
  expect(section.queryByRole("status")).toBeNull();
  expect(section.queryByText("Numéros de ligne")).toBeNull();
  expect((section.getByLabelText("Paiements") as HTMLTextAreaElement).value).toBe("");
  expect((section.getByLabelText("Justificatifs") as HTMLTextAreaElement).value).toBe("");
});

it("counts lines on both sides, never repeats references and clears the preview on edit or retry", async () => {
  const post = vi.fn()
    .mockResolvedValueOnce(Response.json({
      matched: [[1, 2]], left_only: [2], right_only: [1, 4], ambiguous_left: [3, 4], ambiguous_right: [3],
    }))
    .mockResolvedValueOnce(Response.json({
      matched: [[1, 1]], left_only: [], right_only: [], ambiguous_left: [], ambiguous_right: [],
    }))
    .mockResolvedValueOnce(new Response("refused", { status: 403 }));
  vi.stubGlobal("fetch", post);
  render(<Routines language="en" versions={[{ ...base, revision: "v2", version: 2, matching: "exact" }]} />);
  const user = userEvent.setup();
  const left = screen.getByLabelText("Paiements");
  const right = screen.getByLabelText("Justificatifs");
  const submit = screen.getByRole("button", { name: "Preview" });
  await user.type(left, "refA{Enter}refB{Enter}refC{Enter}refC");
  await user.type(right, "refD{Enter}refA{Enter}refC{Enter}refE");
  await user.click(submit);
  const receipt = await screen.findByRole("status");
  expect(receipt.textContent).toContain("Preview only");
  expect(receipt.textContent).toContain("Rapprochement · v2");
  expect(receipt.textContent).toContain("Only the rule was approved. No changes were applied or verified.");
  expect(receipt.textContent).toContain("Unique matches: 1");
  expect(receipt.textContent).toContain("Lines to review: 6");
  const summary = screen.getByText("Line numbers");
  await user.click(summary);
  const details = summary.closest("details")!;
  expect(details.open).toBe(true);
  expect(details.textContent).toContain("1 ↔ 2");
  expect(details.textContent).toContain("Paiements: 2 · Justificatifs: 1, 4");
  expect(details.textContent).toContain("Paiements: 3, 4 · Justificatifs: 3");
  expect(receipt.textContent).not.toContain("ref");
  expect(details.textContent).not.toContain("ref");
  expect(post).toHaveBeenCalledTimes(1);
  await user.clear(left);
  expect(screen.queryByRole("status")).toBeNull();
  expect(screen.queryByText("Line numbers")).toBeNull();
  await user.clear(right);
  await user.type(left, "refA");
  await user.type(right, "refA");
  await user.click(submit);
  expect((await screen.findByRole("status")).textContent).toContain("Lines to review: 0");
  expect(screen.getByText("Line numbers").closest("details")?.open).toBe(false);
  await user.click(submit);
  const failed = await screen.findByRole("alert");
  expect(failed.textContent).toContain("Rule v2: no preview result available.");
  expect(failed.textContent).not.toMatch(/refA|refused|Rapprochement|Paiements|Justificatifs/);
  expect(screen.queryByRole("status")).toBeNull();
  expect(screen.queryByText("Line numbers")).toBeNull();
  await user.clear(left);
  expect(screen.queryByRole("alert")).toBeNull();
  expect(post).toHaveBeenCalledTimes(3);
});

it.each(["report", "refusal"])("ignores a late %s for another revision and never echoes a refusal body", async late => {
  let finish!: (response: Response) => void;
  let signal: AbortSignal | null | undefined;
  let calls = 0;
  const section = within(await open(async request => {
    if (++calls === 1) {
      signal = request.signal;
      return new Promise<Response>(resolve => { finish = resolve; });
    }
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
  expect(signal?.aborted).toBe(true);
  await act(async () => finish(late === "report" ? Response.json({
    matched: [[1, 1]], left_only: [], right_only: [], ambiguous_left: [], ambiguous_right: [],
  }) : new Response("sensitive earlier refusal", { status: 403 })));
  expect(section.queryByRole("status")).toBeNull();
  expect(section.queryByRole("alert")).toBeNull();
  await run();
  const unavailable = await section.findByRole("alert");
  expect(unavailable.textContent).toContain("Règle v1 : aucun résultat de simulation disponible.");
  expect(unavailable.textContent).toContain("Cette version est indisponible.");
  expect(unavailable.textContent).not.toContain("sensitive body");
  await user.selectOptions(section.getByRole("combobox"), "new");
  expect(section.queryByRole("alert")).toBeNull();
  expect(calls).toBe(2);
});

it.each(["before", "after"])("keeps the lists when the owner stops waiting and ignores a late reply %s their retry completes", async order => {
  const requests: { init: RequestInit; finish: (reply: Response) => void }[] = [];
  const section = within(await open(init => new Promise(resolve => requests.push({ init, finish: resolve }))));
  const user = userEvent.setup();
  const left = section.getByRole("textbox", { name: "Paiements" }) as HTMLTextAreaElement;
  const right = section.getByRole("textbox", { name: "Justificatifs" }) as HTMLTextAreaElement;
  const preview = section.getByRole("button", { name: "Simuler" });
  await user.type(left, "A{Enter}B{Enter}");
  await user.type(right, "B");
  await user.click(preview);
  const stop = section.getByRole("button", { name: "Ne plus attendre" });
  await user.click(preview);
  expect(requests).toHaveLength(1);
  await user.tab();
  expect(document.activeElement).toBe(stop);
  await user.keyboard("{Enter>3/}");
  expect(document.activeElement).toBe(preview);
  expect(requests[0]?.init.signal?.aborted).toBe(true);
  expect(requests).toHaveLength(1);
  expect([left.value, right.value]).toEqual(["A\nB\n", "B"]);
  expect(section.queryByRole("status")).toBeNull();
  expect(section.queryByRole("alert")).toBeNull();

  await user.clear(right);
  await user.type(right, "C");
  await user.click(preview);
  expect(requests.map(({ init }) => JSON.parse(init.body as string))).toEqual([
    { revision: "new", left: ["A", "B"], right: ["B"] },
    { revision: "new", left: ["A", "B"], right: ["C"] },
  ]);
  const old = () => act(async () => {
    requests[0]!.finish(order === "before"
      ? new Response("outdated refusal", { status: 404 })
      : Response.json({ matched: [[2, 1]], left_only: [1], right_only: [], ambiguous_left: [], ambiguous_right: [] }));
  });
  if (order === "before") {
    await old();
    expect(section.getByRole("button", { name: "Ne plus attendre" })).toBeDefined();
    expect(section.queryByRole("alert")).toBeNull();
  }
  await user.tab(); // A normal completion must not strand focus on the disappearing button either.
  await act(async () => requests[1]!.finish(Response.json({
    matched: [], left_only: [1, 2], right_only: [1], ambiguous_left: [], ambiguous_right: [],
  })));
  if (order === "after") await old();
  expect(document.activeElement).toBe(preview);
  expect((await section.findByRole("status")).textContent).toContain("Lignes à examiner : 3");
  expect(section.queryByRole("alert")).toBeNull();
  expect(requests).toHaveLength(2);
});

it.each(["stop", "busy preview"])("does not retry when Space is released after the %s action has ended", async origin => {
  const replies: ((reply: Response) => void)[] = [];
  const section = within(await open(() => new Promise(resolve => replies.push(resolve))));
  const user = userEvent.setup();
  await user.type(section.getByLabelText("Paiements"), "A");
  await user.type(section.getByLabelText("Justificatifs"), "A");
  const preview = section.getByRole("button", { name: "Simuler" });
  await user.click(preview);
  if (origin === "stop") await user.tab();
  await user.keyboard("[Space>]");
  await act(async () => replies[0]!(Response.json({
    matched: [[1, 1]], left_only: [], right_only: [], ambiguous_left: [], ambiguous_right: [],
  })));
  expect(document.activeElement).toBe(preview);
  await user.keyboard("[/Space]");
  expect(replies).toHaveLength(1);
  expect(section.getByRole("status").textContent).toContain("Lignes à examiner : 0");
  await user.keyboard("[Space]");
  expect(replies).toHaveLength(2);
});

it("requires a fresh Enter press for each completed preview", async () => {
  const post = vi.fn(async () => Response.json({
    matched: [[1, 1]], left_only: [], right_only: [], ambiguous_left: [], ambiguous_right: [],
  }));
  const section = within(await open(post));
  const user = userEvent.setup();
  await user.type(section.getByLabelText("Paiements"), "A");
  await user.type(section.getByLabelText("Justificatifs"), "A");
  await user.tab();
  await user.keyboard("{Enter>3/}");
  expect(post).toHaveBeenCalledTimes(1);
  await user.keyboard("{Enter}");
  expect(post).toHaveBeenCalledTimes(2);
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
  expect(alert.textContent).toContain("Rule v1: no preview result available.");
  expect(alert.textContent).toContain("Check both lists");
  expect(alert.textContent).not.toContain("sensitive body");
  expect(post).toHaveBeenCalledWith("/auth/settings/routines/preview", expect.objectContaining({
    redirect: "error", body: JSON.stringify({ revision: "v1", left: ["A"], right: ["A"] }),
  }));
});

it("replaces a previous preview with no result when the node omits lines, until an explicit retry", async () => {
  const good = { matched: [[1, 1]], left_only: [2], right_only: [], ambiguous_left: [], ambiguous_right: [] };
  const post = vi.fn()
    .mockResolvedValueOnce(Response.json(good))
    .mockResolvedValueOnce(Response.json({ ...good, matched: [], left_only: [] }))
    .mockResolvedValueOnce(Response.json(good));
  const section = within(await open(post));
  const user = userEvent.setup();
  await user.type(section.getByLabelText("Paiements"), "A{Enter}B{Enter}");
  await user.type(section.getByLabelText("Justificatifs"), "A");
  const preview = section.getByRole("button", { name: "Simuler" });
  await user.click(preview);
  expect((await section.findByRole("status")).textContent).toContain("Lignes à examiner : 1");
  await user.click(preview);
  expect((await section.findByRole("alert")).textContent).toContain("Règle v2 : aucun résultat de simulation disponible.");
  expect(section.queryByRole("status")).toBeNull();
  expect(section.queryByText("Numéros de ligne")).toBeNull();
  expect((section.getByLabelText("Paiements") as HTMLTextAreaElement).value).toBe("A\nB\n");
  expect(post).toHaveBeenCalledTimes(2);
  await user.click(preview);
  expect((await section.findByRole("status")).textContent).toContain("Lignes à examiner : 1");
  expect(section.queryByRole("alert")).toBeNull();
  expect(post).toHaveBeenCalledTimes(3);
});

it.each([
  { language: "fr", preview: "Simuler", notice: /dernière version enregistrée de cette règle : v3.*les deux listes/i },
  { language: "en", preview: "Preview", notice: /latest saved version of this rule: v3.*both lists/i },
] as const)("shows newer saved versions of the selected rule without switching or replaying its preview ($language)", async ({ language, preview, notice }) => {
  const first = { title: "Inventory", left: "Expected", right: "Observed", revision: "first", version: 1, matching: "exact" as const };
  const second = { ...first, revision: "second", version: 2, matching: "ignore_ascii_case" as const };
  const third = { ...first, revision: "third", version: 3 };
  // Titles are case-sensitive on the node: this revision belongs to a different rule.
  const other = { ...first, title: "inventory", revision: "other", version: 9 };
  const otherOld = { ...other, revision: "other-old", version: 1 };
  const post = vi.fn(async () => Response.json({
    matched: [[1, 1]], left_only: [], right_only: [], ambiguous_left: [], ambiguous_right: [],
  }));
  vi.stubGlobal("fetch", post);
  const { rerender } = render(<Routines versions={[first]} language={language} />);
  const user = userEvent.setup();
  await user.type(screen.getByRole("textbox", { name: "Expected" }), "part-A");
  await user.type(screen.getByRole("textbox", { name: "Observed" }), "part-A");
  rerender(<Routines versions={[second, first]} language={language} />);
  expect((screen.getByRole("combobox", { description: /\bv2\b/ }) as HTMLSelectElement).value).toBe("first");
  expect(screen.getAllByDisplayValue("part-A")).toHaveLength(2);
  expect(post).not.toHaveBeenCalled();
  await user.click(screen.getByRole("button", { name: preview }));
  const receipt = (await screen.findByRole("status")).textContent;
  expect(receipt).toContain("Inventory · v1");

  rerender(<Routines versions={[other, third, second, first, otherOld]} language={language} />);
  const select = screen.getByRole("combobox", { description: notice }) as HTMLSelectElement;
  expect(select.value).toBe("first");
  expect(screen.getAllByDisplayValue("part-A")).toHaveLength(2);
  expect(screen.getByRole("status").textContent).toBe(receipt);
  expect(screen.getAllByRole("button")).toHaveLength(1);

  await user.selectOptions(select, "other-old");
  expect(screen.queryByText(notice)).toBeNull();
  expect(screen.getByRole("combobox", { description: /\bv9\b/ })).toBe(select);
  expect(screen.queryByDisplayValue("part-A")).toBeNull();
  expect(screen.queryByRole("status")).toBeNull();
  await user.selectOptions(select, "other");
  expect(screen.getByRole("combobox", { description: "" })).toBe(select);
  await user.selectOptions(select, "second");
  expect(screen.getByRole("combobox", { description: notice })).toBe(select);
  await user.selectOptions(select, "third");
  expect(screen.queryByText(notice)).toBeNull();
  expect(screen.getByRole("combobox", { description: "" })).toBe(select);
  expect(post).toHaveBeenCalledTimes(1);
  expect(post).toHaveBeenCalledWith("/auth/settings/routines/preview", expect.objectContaining({
    body: JSON.stringify({ revision: "first", left: ["part-A"], right: ["part-A"] }),
  }));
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
