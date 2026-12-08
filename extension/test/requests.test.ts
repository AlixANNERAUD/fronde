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

  test("makes the tab ready when the node takes the confirmation", async () => {
    const { result, approvals } = dependencies();
    const asked = handleRequest({ type: "sign_in", id: "1", service: "bank", url: bank }, result);
    await next(approvals);
    approvals.answer("1", true);
    await next(approvals);
    approvals.answer("1", "cancelled");
    await asked;
    expect(result.signedIn).toHaveBeenCalledWith(5);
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
