import { describe, expect, it } from "vitest";
import {
  accountNameProblem,
  modelProviderName,
  modelProviderProblem,
  passwordProblem,
  providerName,
  signingIn,
  usageLine,
  type Settings,
} from "./settings";

const settings = (state?: "starting" | "waiting" | "done" | "failed"): Settings => ({
  accounts: [
    {
      name: "work",
      provider: "codex",
      default: true,
      signed_in: false,
      method: "device",
      windows: [],
      ...(state ? { sign_in: { state, paste: false } } : {}),
    },
  ],
  restart_needed: false,
  schedules: [],
  password: { change: true },
});

describe("the settings model", () => {
  it("asks again only while a sign-in goes on", () => {
    expect(signingIn(undefined)).toBe(false);
    expect(signingIn(settings())).toBe(false);
    expect(signingIn(settings("starting"))).toBe(true);
    expect(signingIn(settings("waiting"))).toBe(true);
    expect(signingIn(settings("done"))).toBe(false);
    expect(signingIn(settings("failed"))).toBe(false);
  });

  it("says each window's use, and nothing of a window reset since", () => {
    const now = Date.parse("2026-12-10T12:00:00Z");
    expect(usageLine([], now)).toBeUndefined();
    expect(
      usageLine(
        [
          { kind: "session", used: 42, resets_at: "2026-12-10T15:00:00Z" },
          { kind: "weekly", used: 18, resets_at: "2026-12-10T11:00:00Z" },
          { kind: "extra", used: null, resets_at: null },
        ],
        now,
      ),
    ).toBe("5 h 42 % · semaine ? · usage payant ?");
  });

  it("checks names and passwords as the server does", () => {
    expect(accountNameProblem("work_2")).toBeUndefined();
    for (const name of ["", "2work", "Work", "wo-rk", "a".repeat(65)]) {
      expect(accountNameProblem(name), name).toBeDefined();
    }
    expect(passwordProblem("short", "short")).toContain("12 caractères");
    expect(passwordProblem("long enough passphrase", "another passphrase")).toContain("différents");
    expect(passwordProblem("long enough passphrase", "long enough passphrase")).toBeUndefined();
    expect(providerName("agy")).toBe("Antigravity");
    expect(providerName("other")).toBe("other");
    expect(providerName("opencode")).toBe("OpenCode");
    expect(modelProviderName({ id: "openai", method: "device" })).toBe("ChatGPT");
    expect(modelProviderName({ id: "openai", method: "env" })).toBe("OpenAI");
    expect(modelProviderName({ id: "togetherai", method: "token" })).toBe("togetherai");
    expect(modelProviderProblem("fireworks-ai")).toBeUndefined();
    for (const id of ["", "-x", "Open Router", "a/b"]) {
      expect(modelProviderProblem(id), id).toBeDefined();
    }
  });
});
