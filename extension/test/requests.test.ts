import { describe, expect, test, vi } from "vitest";
import { Approvals } from "../src/approvals.ts";
import { Vault } from "../src/placeholders.ts";
import { RecordStore } from "../src/records.ts";
import { handleRequest, type RequestDependencies } from "../src/requests.ts";
import { memoryGate } from "./helpers.ts";

const bank = "https://bank.example";

function dependencies(approved: string[] = []) {
  const approvals = new Approvals(() => undefined);
  const vault = new Vault();
  const gate = memoryGate(approved);
  const result: RequestDependencies = {
    gate,
    approvals,
    runner: {
      fetch,
      gate,
      vault,
      forceHeaders: async () => async () => undefined,
      watchRedirects: () => ({ target: async () => undefined, stop: () => undefined }),
    },
    records: new RecordStore(vault),
    exportCookies: vi.fn(async () => []),
    page: vi.fn(),
    openSignIn: vi.fn(async () => 5),
    signedIn: vi.fn(async (tab: number) => ({ tab, url: `${bank}/home` })),
    handedTab: vi.fn(),
    refusePaused: () => undefined,
  };
  return { result, approvals };
}

const next = async (approvals: Approvals) => {
  await vi.waitFor(() => expect(approvals.list()).toHaveLength(1));
  return approvals.list()[0]!;
};

describe("requests that need the person", () => {
  test("asks for one origin, and not twice", async () => {
    const { result, approvals } = dependencies();
    const asked = handleRequest({ type: "permission", id: "1", service: "bank", origin: `${bank}/login` }, result);
    expect(await next(approvals)).toMatchObject({ origins: [bank], patterns: [`${bank}/*`] });
    approvals.answer("1", true);
    await expect(asked).resolves.toEqual({ granted: true });

    const allowed = dependencies([bank]);
    await expect(
      handleRequest({ type: "permission", id: "2", service: "bank", origin: bank }, allowed.result),
    ).resolves.toEqual({ granted: true });
  });

  test("reports a refusal", async () => {
    const { result, approvals } = dependencies();
    const asked = handleRequest({ type: "permission", id: "1", service: "bank", origin: bank }, result);
    await next(approvals);
    approvals.answer("1", false);
    await expect(asked).rejects.toMatchObject({ code: "declined" });
  });

  test("signs in with a click to open and a click to confirm", async () => {
    const { result, approvals } = dependencies();
    const asked = handleRequest(
      { type: "sign_in", id: "1", service: "bank", url: `${bank}/login`, origins: ["https://api.bank.example"] },
      result,
    );
    expect(await next(approvals)).toMatchObject({
      stage: "open",
      patterns: [`${bank}/*`, "https://api.bank.example/*"],
    });
    expect(result.openSignIn).not.toHaveBeenCalled();
    approvals.answer("1", true);
    expect(await next(approvals)).toMatchObject({ stage: "confirm", patterns: [] });
    expect(result.openSignIn).toHaveBeenCalledWith(`${bank}/login`);
    approvals.answer("1", true);
    await expect(asked).resolves.toEqual({ tab: 5, url: `${bank}/home` });
  });

  test.each(["confirm", "cancel"])("handles %s from the node", async (action) => {
    const { result, approvals } = dependencies();
    const confirm = new EventTarget();
    const cancel = new AbortController();
    const asked = handleRequest({ type: "sign_in", id: "1", service: "bank", url: bank }, result, {
      confirmed: confirm,
      cancelled: cancel.signal,
    });
    await next(approvals);
    expect(result.openSignIn).not.toHaveBeenCalled();
    approvals.answer("1", true);
    expect(await next(approvals)).toMatchObject({ stage: "confirm" });
    expect(result.signedIn).not.toHaveBeenCalled();
    if (action === "cancel") {
      cancel.abort();
      await expect(asked).rejects.toMatchObject({ code: "declined" });
      expect(result.signedIn).not.toHaveBeenCalled();
    } else {
      confirm.dispatchEvent(new Event("confirm"));
      await expect(asked).resolves.toMatchObject({ tab: 5 });
      expect(result.signedIn).toHaveBeenCalledWith(5);
    }
  });

  test.each(["node", "popup"])("ignores early confirmations and accepts a later click from the %s", async (source) => {
    const { result, approvals } = dependencies();
    let opened!: (tab: number) => void;
    vi.mocked(result.openSignIn).mockImplementation(() => new Promise((resolve) => (opened = resolve)));
    const confirm = new EventTarget();
    const asked = handleRequest({ type: "sign_in", id: "1", service: "bank", url: bank }, result, {
      confirmed: confirm,
      cancelled: new AbortController().signal,
    });

    expect(await next(approvals)).toMatchObject({ stage: "open" });
    confirm.dispatchEvent(new Event("confirm"));
    approvals.answer("1", true);
    await vi.waitFor(() => expect(result.openSignIn).toHaveBeenCalled());
    confirm.dispatchEvent(new Event("confirm"));
    opened(5);

    expect(await next(approvals)).toMatchObject({ stage: "confirm" });
    expect(result.signedIn).not.toHaveBeenCalled();
    if (source === "node") confirm.dispatchEvent(new Event("confirm"));
    else approvals.answer("1", true);
    await expect(asked).resolves.toMatchObject({ tab: 5 });
  });

  test("does not accept cancellation sent while the sign-in tab opens", async () => {
    const { result, approvals } = dependencies();
    let opened!: (tab: number) => void;
    vi.mocked(result.openSignIn).mockImplementation(() => new Promise((resolve) => (opened = resolve)));
    const cancel = new AbortController();
    const asked = handleRequest({ type: "sign_in", id: "1", service: "bank", url: bank }, result, {
      cancelled: cancel.signal,
      confirmed: new EventTarget(),
    });
    await next(approvals);
    approvals.answer("1", true);
    await vi.waitFor(() => expect(result.openSignIn).toHaveBeenCalled());
    cancel.abort();
    opened(5);
    await expect(asked).rejects.toMatchObject({ code: "declined" });
    expect(result.signedIn).not.toHaveBeenCalled();
    expect(approvals.list()).toEqual([]);
  });

  test("exports cookies only after a click, also for an allowed origin", async () => {
    const { result, approvals } = dependencies([bank]);
    const asked = handleRequest({ type: "export_cookies", id: "1", service: "bank", origins: [bank] }, result);
    await next(approvals);
    expect(result.exportCookies).not.toHaveBeenCalled();
    approvals.answer("1", true);
    await expect(asked).resolves.toEqual({ cookies: [] });
    expect(result.exportCookies).toHaveBeenCalledWith([bank]);
  });

  test("ends what waits when the connection drops, and accepts nothing", async () => {
    const { result, approvals } = dependencies();
    const asked = handleRequest({ type: "export_cookies", id: "1", service: "bank", origins: [bank] }, result);
    await next(approvals);
    approvals.clear();
    expect(approvals.list()).toEqual([]);
    await expect(asked).rejects.toMatchObject({ code: "declined" });
    expect(result.exportCookies).not.toHaveBeenCalled();

    // A sign-in that the person did not confirm records no tab.
    const signIn = handleRequest({ type: "sign_in", id: "2", service: "bank", url: bank }, result);
    await next(approvals);
    approvals.answer("2", true);
    await next(approvals);
    approvals.clear();
    await expect(signIn).rejects.toMatchObject({ code: "declined" });
    expect(result.signedIn).not.toHaveBeenCalled();
  });

  test("accepts nothing that the node cancels", async () => {
    const { result, approvals } = dependencies();
    const asked = handleRequest({ type: "export_cookies", id: "1", service: "bank", origins: [bank] }, result);
    await next(approvals);
    approvals.answer("1", "cancelled");
    await expect(asked).rejects.toMatchObject({ code: "declined" });
    expect(result.exportCookies).not.toHaveBeenCalled();
  });
});
