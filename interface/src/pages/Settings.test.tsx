import { act, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { App } from "../App";
import type { Account, Settings } from "../model/settings";
import { FakeSocket } from "../test-socket";

const account = (name: string, extra: Partial<Account> = {}): Account => ({
  name,
  provider: "codex",
  default: false,
  signed_in: false,
  method: "device",
  windows: [],
  ...extra,
});

const view = (extra: Partial<Settings> = {}): Settings => ({
  accounts: [
    account("claude", { provider: "claude", default: true, signed_in: true, method: "token" }),
    account("work"),
  ],
  restart_needed: false,
  schedules: [
    {
      id: 3,
      title: "Résumé du matin",
      rule: "chaque jour à 8 h 00",
      provider: "claude",
      account: null,
      enabled: true,
      next_run: "2026-12-11T07:00:00Z",
      last_run: null,
    },
  ],
  password: { change: true },
  ...extra,
});

type Sent = { method: string; path: string; body: unknown };

/** A node whose settings are `state()`, which answers each change with `answer`. */
function node(
  state: (signal?: AbortSignal | null) => Settings | Promise<Settings>,
  answer: (sent: Sent) => Response | Promise<Response> = () => new Response(null, { status: 204 }),
) {
  const sent: Sent[] = [];
  vi.stubGlobal(
    "fetch",
    vi.fn(async (path: string, init?: RequestInit) => {
      const method = init?.method ?? "GET";
      if (path === "/auth/services") return Response.json([]);
      if (path === "/auth/machines") return Response.json({ peers: [], links: [], can_open: false });
      if (method === "GET") {
        expect(path).toBe("/auth/settings");
        return Response.json(await state(init?.signal));
      }
      const body = typeof init?.body === "string" ? (JSON.parse(init.body) as unknown) : undefined;
      sent.push({ method, path, body });
      return answer({ method, path, body });
    }),
  );
  return sent;
}

async function open(section: "connections" | "profile" | "administration" = "connections") {
  const path = section === "connections" ? "/connections" :
    section === "administration" ? "/settings?section=administration" : "/settings";
  history.pushState(null, "", path);
  render(<App />);
  const headings = {
    connections: "Comptes des abonnements",
    profile: "Tâches planifiées",
    administration: "Mot de passe de l'interface",
  };
  await screen.findByRole("heading", { name: headings[section] });
}

const row = (name: string) => within(screen.getByRole("listitem", { name }));

describe("the settings page", () => {
  beforeEach(() => FakeSocket.install());
  afterEach(() => {
    vi.useRealTimers();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
    localStorage.clear();
  });

  it("opens from the gear of the conversation", async () => {
    node(() => view());
    history.pushState(null, "", "/");
    render(<App />);
    await act(async () => {
      const socket = FakeSocket.last();
      socket.open();
      socket.receive({ type: "hello", log_id: "main", last_seq: 0, thread: 1 });
    });
    await userEvent.click(await screen.findByRole("link", { name: "Réglages" }));
    expect(location.pathname).toBe("/settings");
    expect(await screen.findByRole("link", { name: "Mon profil", current: "page" })).toBeTruthy();
    expect(screen.queryByRole("heading", { name: "Comptes des abonnements" })).toBeNull();
    expect(screen.queryByLabelText("Mot de passe actuel")).toBeNull();
  });

  it("shows the accounts, and signs one in by its code", async () => {
    let signIn: Account["sign_in"];
    const sent = node(() => {
      const state = view();
      if (signIn) state.accounts[1] = account("work", { sign_in: signIn });
      return state;
    }, () => {
      signIn = { state: "waiting", paste: false, url: "https://auth.example.com/device", code: "WXYZ-1234" };
      return new Response(null, { status: 204 });
    });
    await open();
    expect(row("claude").getByText("connecté")).toBeTruthy();
    expect(row("claude").getByText("par défaut")).toBeTruthy();
    expect(row("work").getByText("non connecté")).toBeTruthy();

    await userEvent.click(row("work").getByRole("button", { name: "Se connecter" }));
    expect(sent).toEqual([{ method: "POST", path: "/auth/settings/accounts/work/sign-in", body: undefined }]);
    expect(await row("work").findByText("WXYZ-1234")).toBeTruthy();
    expect(row("work").getByRole("link", { name: "Ouvrir la page de connexion" }).getAttribute("href")).toBe(
      "https://auth.example.com/device",
    );
  });

  it.each([false, true])("shows usage only when no account restart is pending (restart_needed: %s)", async (restart_needed) => {
    const sent = node(() => view({
      restart_needed,
      accounts: [
        account("home", {
          provider: "claude", method: "token", signed_in: true,
          windows: [{ kind: "session", used: 42, resets_at: null }, { kind: "extra", used: null, resets_at: null }],
        }),
        account("work", { signed_in: true, windows: [{ kind: "weekly", used: 73, resets_at: null }] }),
      ],
    }));
    await open();
    const accounts = within(screen.getByRole("region", { name: "Comptes des abonnements" }));
    if (restart_needed) {
      expect(accounts.getByRole("status").textContent).toMatch(/^Redémarre Fronde/);
      expect(accounts.queryAllByText(/%|5 h|semaine|usage payant/)).toHaveLength(0);
    } else {
      expect(row("home").getByText("5 h 42 % · usage payant ?")).toBeTruthy();
      expect(row("work").getByText("semaine 73 %")).toBeTruthy();
    }
    for (const name of ["home", "work"]) {
      expect(row(name).getByRole("button", { name: "Se connecter" })).toBeTruthy();
      expect(row(name).getByRole("button", { name: "Retirer" })).toBeTruthy();
    }
    expect(accounts.getByRole("button", { name: "Ajouter un compte" })).toBeTruthy();
    expect(sent).toEqual([]);
  });

  it("shows a successful sign-in even when the answer takes longer than the polling interval", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    let state: "waiting" | "done" = "waiting";
    node(async () => {
      const data = view();
      data.accounts[1] = account("work", { signed_in: state === "done", sign_in: { state, paste: false } });
      if (state === "done") await new Promise((resolve) => setTimeout(resolve, 2_500));
      return data;
    });
    await open();
    expect(await row("work").findByRole("button", { name: "Annuler la connexion" })).toBeTruthy();
    state = "done";
    await act(() => vi.advanceTimersByTimeAsync(4_600));
    expect(row("work").getByText("Connexion réussie.")).toBeTruthy();
  });

  it.each(["refused", "lost reply", "still active after acknowledgment"])(
    "lets the owner check and retry an unconfirmed sign-in cancellation: %s", async (result) => {
      let signingIn = true;
      let attempts = 0;
      const sent = node(() => view({ accounts: [
        account("work", { sign_in: signingIn
          ? { state: "waiting", paste: false, url: "https://provider.invalid/device", code: "TEST-1234" }
          : undefined }),
        account("personal"),
      ] }), () => {
        if (++attempts === 1) {
          if (result === "refused") return Response.json({ error: "Refused." }, { status: 409 });
          if (result === "lost reply") throw new Error("offline");
        } else signingIn = false;
        return new Response(null, { status: 204 });
      });
      await open();
      const work = row("work");
      const cancel = () => work.getByRole("button", { name: "Annuler la connexion" });
      await userEvent.click(cancel());
      expect((await work.findByRole("alert")).textContent).toMatch(/annulation.*pas confirmée/i);
      expect(work.getByText("TEST-1234")).toBeTruthy();
      expect(row("personal").queryByRole("alert")).toBeNull();
      const request = { method: "DELETE", path: "/auth/settings/accounts/work/sign-in", body: undefined };
      expect(sent).toEqual([request]);

      await userEvent.click(cancel());
      expect(await work.findByRole("button", { name: "Se connecter" })).toBeTruthy();
      expect(work.queryByRole("alert")).toBeNull();
      expect(work.queryByText("TEST-1234")).toBeNull();
      expect(sent).toEqual([request, request]);
    },
  );

  it.each(["done", "failed"] as const)("does not carry a cancellation warning past a %s sign-in", async (terminal) => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    let sign_in: NonNullable<Account["sign_in"]> = { state: "starting", paste: false };
    const sent = node(() => view({ accounts: [account("work", { sign_in, signed_in: sign_in.state === "done" })] }),
      ({ method }) => {
        if (method === "POST") sign_in = { state: "waiting", paste: false, url: "https://provider.invalid/device", code: "NEXT-1234" };
        return new Response(null, { status: 204 });
      });
    await open();
    const work = row("work");
    await userEvent.click(work.getByRole("button", { name: "Annuler la connexion" }));
    expect((await work.findByRole("alert")).textContent).toMatch(/annulation.*pas confirmée/i);
    const failure = "La connexion n'a pas abouti.";
    sign_in = { state: terminal, paste: false, ...(terminal === "failed" ? { message: failure } : {}) };
    await act(() => vi.advanceTimersByTimeAsync(2_050));
    expect(work.queryByText(/annulation.*pas confirmée/i)).toBeNull();
    expect(work.getByText(terminal === "done" ? "Connexion réussie." : failure)).toBeTruthy();
    expect(sent.map(({ method }) => method)).toEqual(["DELETE"]);

    await userEvent.click(work.getByRole("button", { name: "Se connecter" }));
    expect(await work.findByText("NEXT-1234")).toBeTruthy();
    expect(work.queryByRole("alert")).toBeNull();
    expect(sent.map(({ method }) => method)).toEqual(["DELETE", "POST"]);
  });

  it.each([
    ["removed", true, false], ["different provider", true, false],
    ["removed", false, false], ["different provider", false, true],
    ["reordered", false, false],
  ] as const)("keeps the viewed sign-in identity on reread: %s, explicitly picked=%s, focus moved=%s", async (change, picked, moved) => {
    const work = account("work");
    const personal = account("personal", { default: true, signed_in: true });
    const initial = picked ? [personal, work] : [work, personal];
    let started = false;
    let finish!: (data: Settings) => void;
    const refreshed = new Promise<Settings>((resolve) => { finish = resolve; });
    const sent = node(() => started ? refreshed : view({ accounts: initial }), () => {
      started = true;
      return new Response(null, { status: 204 });
    });
    await open();
    const region = screen.getByRole("region", { name: "Comptes des abonnements" });
    const accounts = within(region);
    if (picked) await userEvent.click(accounts.getByRole("button", { name: "work" }));
    expect(accounts.getByRole("button", { name: "work", pressed: true })).toBeTruthy();
    const start = row("work").getByRole("button", { name: "Se connecter" });
    start.focus();
    await userEvent.keyboard("{Enter}");
    const search = screen.getByRole("combobox", { name: "Rechercher dans les réglages" });
    if (moved) await userEvent.click(search);
    const next = [personal];
    if (change === "different provider") next.push(account("work", { provider: "opencode", method: "opencode" }));
    if (change === "reordered") next.push(work);
    await act(async () => finish(view({ accounts: next })));

    if (change === "reordered") {
      expect(accounts.getByRole("button", { name: "work", pressed: true })).toBeTruthy();
      expect(region.querySelector("[data-selected] h3")?.textContent).toBe("work");
    } else {
      expect(accounts.queryByRole("button", { pressed: true })).toBeNull();
      const notice = accounts.getByRole("status");
      expect(notice.textContent).toMatch(/Codex.*work/);
      expect(region.querySelector("[data-selected] button")).toBeNull();
      expect(document.activeElement).toBe(moved ? search : notice);
      await userEvent.click(accounts.getByRole("button", { name: "personal" }));
      expect(accounts.getByRole("button", { name: "personal", pressed: true })).toBeTruthy();
    }
    expect(sent).toEqual([{ method: "POST", path: "/auth/settings/accounts/work/sign-in", body: undefined }]);
  });

  it.each(["removed", "different provider", "failed read", "fallback configuration"])(
    "keeps an existing account pick during sign-in polling: %s", async (change) => {
      vi.useFakeTimers({ shouldAdvanceTime: true });
      const personal = account("personal", { sign_in: { state: "waiting", paste: false } });
      const work = account("work");
      let interrupted = false;
      const sent = node(() => {
        if (!interrupted) return view({ accounts: [personal, work] });
        if (change === "failed read") throw Error("offline");
        if (change === "fallback configuration") return view({ accounts: [personal, work], accounts_error: "Unavailable." });
        return view({ accounts: change === "removed" ? [personal] : [personal, { ...work, provider: "opencode", method: "opencode" }] });
      });
      await open();
      const region = screen.getByRole("region", { name: "Comptes des abonnements" });
      const accounts = within(region);
      await userEvent.click(accounts.getByRole("button", { name: "work" }));
      interrupted = true;
      await act(() => vi.advanceTimersByTimeAsync(2_050));
      expect(accounts.queryByRole("button", { pressed: true })).toBeNull();
      const notice = accounts.getByRole("status");
      expect(notice.textContent).toMatch(/Codex.*work/);
      expect(document.activeElement).toBe(notice);
      interrupted = false;
      await act(() => vi.advanceTimersByTimeAsync(2_050));
      expect(accounts.getByRole("button", { name: "work", pressed: true })).toBeTruthy();
      expect(document.activeElement).toBe(row("work").getByRole("heading"));
      expect(sent).toEqual([]);
    },
  );

  it("does not implicitly open a cached account or carry a previous cached choice across a fresh read", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    const accounts = [account("work"), account("personal", { sign_in: { state: "waiting", paste: false } })];
    let cached = true;
    const sent = node(() => view({ accounts, ...(cached ? { accounts_error: "Unavailable." } : {}) }));
    await open();
    const list = within(screen.getByRole("region", { name: "Comptes des abonnements" }));
    const pressed = () => list.queryByRole("button", { pressed: true });
    expect(pressed()).toBeNull();
    await userEvent.click(list.getByRole("button", { name: "work" }));
    expect(pressed()?.getAttribute("aria-label")).toBe("work");
    cached = false;
    await act(() => vi.advanceTimersByTimeAsync(2_050));
    expect(pressed()?.getAttribute("aria-label")).toBe("work");
    cached = true;
    await act(() => vi.advanceTimersByTimeAsync(2_050));
    expect(pressed()).toBeNull();
    expect(list.getByRole("status").textContent).toMatch(/Codex.*work/);
    expect(sent).toEqual([]);
  });

  it("sends the token of a Claude account, and never reads it back", async () => {
    const sent = node(() => view());
    await open();
    await userEvent.click(row("claude").getByRole("button", { name: "Se connecter" }));
    const field = row("claude").getByLabelText(/Jeton affiché/);
    expect(field.getAttribute("type")).toBe("password");
    await userEvent.type(field, "fake-token");
    await userEvent.click(row("claude").getByRole("button", { name: "Enregistrer" }));
    expect(sent).toEqual([
      { method: "POST", path: "/auth/settings/accounts/claude/token", body: { token: "fake-token" } },
    ]);
  });

  it("lists an OpenCode account's model providers, and connects one by key or sign-in", async () => {
    const sent = node(() =>
      view({
        accounts: [
          account("router", {
            provider: "opencode",
            method: "opencode",
            model_providers: [
              { id: "openrouter", method: "token", connected: true },
              { id: "github-copilot", method: "device", connected: false },
            ],
          }),
        ],
      }),
    );
    await open();
    const router = row("router");
    expect(router.getByText("OpenCode")).toBeDefined();
    const copilot = within(router.getByRole("listitem", { name: "GitHub Copilot" }));
    await userEvent.click(copilot.getByRole("button", { name: "Se connecter" }));
    const openrouter = within(router.getByRole("listitem", { name: "OpenRouter" }));
    await userEvent.click(openrouter.getByRole("button", { name: "Changer la clé" }));
    const field = openrouter.getByLabelText("Clé d'API OpenRouter");
    expect(field.getAttribute("type")).toBe("password");
    await userEvent.type(field, "fake-key");
    await userEvent.click(openrouter.getByRole("button", { name: "Enregistrer" }));

    await userEvent.click(router.getByRole("button", { name: "Ajouter un fournisseur de modèles" }));
    const choice = router.getByLabelText("Fournisseur de modèles");
    const options = within(choice).getAllByRole("option").map((option) => option.textContent);
    expect(options.filter((option) => /claude/i.test(option ?? ""))).toEqual([]);
    expect(options).not.toContain("Anthropic (connexion)");
    await userEvent.selectOptions(choice, "Autre (clé d'API)");
    await userEvent.type(router.getByLabelText("Identifiant OpenCode"), "togetherai");
    await userEvent.type(router.getByLabelText("Clé d'API"), "another-key");
    await userEvent.click(router.getByRole("button", { name: "Enregistrer" }));

    await userEvent.type(router.getByLabelText(/Modèle par défaut/), " openrouter/auto ");
    await userEvent.click(router.getByRole("button", { name: "Enregistrer le modèle" }));
    expect(sent.pop()).toEqual({
      method: "POST",
      path: "/auth/settings/accounts/router/model",
      body: { model: "openrouter/auto" },
    });

    const root = "/auth/settings/accounts/router/providers";
    expect(sent).toEqual([
      { method: "POST", path: `${root}/github-copilot/sign-in`, body: undefined },
      { method: "POST", path: `${root}/openrouter/key`, body: { token: "fake-key" } },
      { method: "POST", path: `${root}/togetherai/key`, body: { token: "another-key" } },
    ]);
  });

  it("discards a draft API key on changing provider, cancelling or leaving connections", async () => {
    const sent = node(() => view({
      accounts: [account("router", { provider: "opencode", method: "opencode" })],
    }));
    await open();
    const add = () => userEvent.click(screen.getByRole("button", { name: "Ajouter un fournisseur de modèles" }));
    const provider = () => screen.getByLabelText("Fournisseur de modèles");
    const key = () => screen.getByLabelText("Clé d'API") as HTMLInputElement;
    await add();
    await userEvent.selectOptions(provider(), "OpenAI (clé d'API)");
    await userEvent.type(key(), "synthetic");
    await userEvent.selectOptions(provider(), "Google (clé d'API)");
    expect(key().value).toBe("");
    await userEvent.type(key(), "synthetic");
    await userEvent.click(screen.getByRole("button", { name: "Annuler" }));
    await add();
    await userEvent.selectOptions(provider(), "Google (clé d'API)");
    expect(key().value).toBe("");
    await userEvent.type(key(), "synthetic");
    await userEvent.click(screen.getByRole("link", { name: "Mon profil" }));
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Langue de l’interface" }), "English");
    expect(Object.entries(localStorage)).toEqual([["fronde.ui.language", "en"]]);
    expect(document.querySelector('input[type="password"]')).toBeNull();
    expect(sent).toEqual([]);
  });

  it("removes an account only after a confirmation", async () => {
    const sent = node(() => view(), () => Response.json({ error: "C'est le seul compte." }, { status: 400 }));
    await open();
    await userEvent.click(row("work").getByRole("button", { name: "Retirer" }));
    expect(sent).toEqual([]);
    await userEvent.click(row("work").getByRole("button", { name: "Retirer le compte" }));
    expect(sent).toEqual([{ method: "DELETE", path: "/auth/settings/accounts/work", body: undefined }]);
    expect((await row("work").findByRole("alert")).textContent).toBe("C'est le seul compte.");
  });

  it("adds an account, after checking its name", async () => {
    const sent = node(() => view());
    await open();
    await userEvent.click(screen.getByRole("button", { name: "Ajouter un compte" }));
    await userEvent.selectOptions(screen.getByLabelText("Fournisseur"), "codex");
    await userEvent.type(screen.getByLabelText("Nom du compte"), "Bad name");
    await userEvent.click(screen.getByRole("button", { name: "Ajouter" }));
    expect(screen.getByRole("alert").textContent).toContain("lettre minuscule");
    expect(sent).toEqual([]);
    await userEvent.clear(screen.getByLabelText("Nom du compte"));
    await userEvent.type(screen.getByLabelText("Nom du compte"), "home");
    await userEvent.click(screen.getByRole("button", { name: "Ajouter" }));
    expect(sent).toEqual([
      { method: "POST", path: "/auth/settings/accounts", body: { provider: "codex", name: "home" } },
    ]);
  });

  async function addWork(provider: string) {
    await userEvent.click(screen.getByRole("button", { name: "Ajouter un compte" }));
    await userEvent.selectOptions(screen.getByLabelText("Fournisseur"), provider);
    await userEvent.type(screen.getByLabelText("Nom du compte"), "work");
    await userEvent.click(screen.getByRole("button", { name: "Ajouter" }));
  }

  it.each(["claude", "codex"])("hands off to the confirmed new %s account without signing in", async (provider) => {
    const method = provider === "claude" ? "token" : "device";
    const home = account("personal", { provider, method, signed_in: true, default: true });
    const work = account("work", { provider, method });
    let accepted = false;
    let finish!: (data: Settings) => void;
    const refreshed = new Promise<Settings>((resolve) => { finish = resolve; });
    const sent = node(() => accepted ? refreshed : view({ accounts: [home] }), () => {
      accepted = true;
      return new Response(null, { status: 204 });
    });
    await open();
    const socket = FakeSocket.last();
    act(() => {
      socket.open();
      socket.receive({ type: "hello", thread: 1, log_id: "main", last_seq: 0 });
    });
    await addWork(provider);
    expect(screen.getByRole("button", { name: "personal", pressed: true })).toBeTruthy();
    expect(screen.queryByRole("heading", { name: "work" })).toBeNull();
    await act(async () => finish(view({ accounts: [home, work], restart_needed: true })));

    expect(screen.getByRole("button", { name: "work", pressed: true })).toBeTruthy();
    expect(document.activeElement).toBe(row("work").getByRole("heading"));
    expect(row("work").getByText("non connecté")).toBeTruthy();
    expect(row("work").getByRole("button", { name: "Se connecter" })).toBeTruthy();
    expect(row("work").queryByText("par défaut")).toBeNull();
    expect(row("personal").getByText("par défaut")).toBeTruthy();
    expect(screen.getByText(/^Redémarre Fronde/)).toBeTruthy();
    expect(sent).toEqual([{ method: "POST", path: "/auth/settings/accounts", body: { provider, name: "work" } }]);
    expect(socket.sent.map(({ type }) => type)).toEqual(["hello"]);
  });

  it.each(["missing", "other provider", "unreadable configuration", "failed read"])(
    "does not substitute any account after adding one when the settings show %s", async (result) => {
      const home = account("personal", { signed_in: true, default: true });
      const stale = account("work", { signed_in: true });
      let accepted = false;
      const sent = node(() => {
        if (!accepted) return view({ accounts: [home] });
        if (result === "failed read") throw Error("offline");
        if (result === "unreadable configuration") return view({ accounts: [home, stale], accounts_error: "Old settings" });
        if (result === "other provider") return view({ accounts: [home, { ...stale, provider: "claude", method: "token" }] });
        return view({ accounts: [home] });
      }, () => {
        accepted = true;
        return new Response(null, { status: 204 });
      });
      await open();
      await addWork("codex");
      const accounts = within(screen.getByRole("region", { name: "Comptes des abonnements" }));
      expect(accounts.queryByRole("button", { pressed: true })).toBeNull();
      expect(accounts.getByRole("status").textContent).toMatch(/Codex.*work/);
      await userEvent.click(accounts.getByRole("button", { name: "personal" }));
      expect(accounts.getByRole("button", { name: "personal", pressed: true })).toBeTruthy();
      expect(sent).toEqual([{ method: "POST", path: "/auth/settings/accounts", body: { provider: "codex", name: "work" } }]);
    },
  );

  it("keeps a later account selection when the addition finishes", async () => {
    const existing = [account("personal"), account("other")];
    let accepted = false;
    let finish!: (data: Settings) => void;
    const refreshed = new Promise<Settings>((resolve) => { finish = resolve; });
    node(() => accepted ? refreshed : view({ accounts: existing }), () => {
      accepted = true;
      return new Response(null, { status: 204 });
    });
    await open();
    await addWork("codex");
    const other = screen.getByRole("button", { name: "other" });
    await userEvent.click(other);
    await act(async () => finish(view({ accounts: [...existing, account("work")] })));
    expect(other.getAttribute("aria-pressed")).toBe("true");
    expect(document.activeElement).toBe(other);
  });

  it.each([
    [true, "removed", false], [true, "reassigned", false],
    [false, "removed", false], [false, "reassigned", false],
    [true, "removed", true], [false, "reassigned", true],
    [true, "read failed", false], [false, "startup fallback", false], [true, "during POST", false],
  ] as const)("never substitutes a concurrent pick (accepted=%s, account=%s, focus elsewhere=%s)", async (accepted, result, moved) => {
    const home = account("personal");
    const atelier = account("atelier", { provider: "claude", method: "token" });
    let submitted = false;
    let finish!: (data: Settings) => void;
    let fail!: (error: Error) => void;
    let acceptPost!: () => void;
    const refreshed = new Promise<Settings>((resolve, reject) => { finish = resolve; fail = reject; });
    const post = new Promise<void>((resolve) => { acceptPost = resolve; });
    const sent = node(() => submitted ? refreshed : view({ accounts: [home, atelier] }), async () => {
      submitted = true;
      if (result === "during POST") await post;
      return accepted ? new Response(null, { status: 204 }) : Response.json({ error: "Refus." }, { status: 400 });
    });
    await open();
    await addWork("codex");
    const accounts = within(screen.getByRole("region", { name: "Comptes des abonnements" }));
    const option = accounts.getByRole("button", { name: "atelier" });
    option.focus();
    await userEvent.keyboard("{Enter}");
    expect(option.getAttribute("aria-pressed")).toBe("true");
    const search = screen.getByRole("combobox", { name: "Rechercher dans les réglages" });
    if (moved) await userEvent.click(search);

    const list = [home];
    if (result === "reassigned") list.push(account("atelier", { provider: "codex" }));
    if (accepted) list.push(account("work"));
    if (result === "during POST") await act(async () => acceptPost());
    if (result === "read failed") await act(async () => fail(Error("offline")));
    else if (result === "startup fallback") await act(async () => finish(view({ accounts: [home, atelier], accounts_error: "Old settings" })));
    else await act(async () => finish(view({ accounts: list })));
    expect(accounts.queryByRole("button", { pressed: true })).toBeNull();
    const notice = accounts.getByRole("status");
    expect(notice.textContent).toMatch(/Claude.*atelier/);
    expect(document.activeElement).toBe(moved ? search : notice);
    if (!accepted) expect(accounts.getByText("Refus.")).toBeTruthy();
    expect(sent).toEqual([{ method: "POST", path: "/auth/settings/accounts", body: { provider: "codex", name: "work" } }]);
  });

  it.each(["reordered", "removed", "different provider"])(
    "does not switch accounts after a refusal if the previous account is %s in the next read", async (result) => {
      const previous = account("z_personal");
      let refused = false;
      const sent = node(() => {
        if (!refused) return view({ accounts: [previous] });
        const accounts = [account("work")];
        if (result === "reordered") accounts.push(previous);
        if (result === "different provider") accounts.push({ ...previous, provider: "claude", method: "token" });
        return view({ accounts });
      }, () => {
        refused = true;
        return Response.json({ error: "Compte déjà présent." }, { status: 400 });
      });
      await open();
      await addWork("codex");
      const accounts = within(screen.getByRole("region", { name: "Comptes des abonnements" }));
      expect(accounts.getByRole("alert").textContent).toBe("Compte déjà présent.");
      if (result === "reordered") expect(accounts.getByRole("button", { name: "z_personal", pressed: true })).toBeTruthy();
      else expect(accounts.queryByRole("button", { pressed: true })).toBeNull();
      expect((screen.getByLabelText("Nom du compte") as HTMLInputElement).value).toBe("work");
      expect(sent).toHaveLength(1);
    },
  );

  it("explains the account name limit in the current language and accepts a correction without truncating", async () => {
    const sent = node(() => view());
    const user = userEvent.setup();
    await open();
    await user.click(screen.getByRole("button", { name: "Ajouter un compte" }));
    const field = screen.getByRole("textbox", { name: "Nom du compte" });
    await user.click(field);
    await user.paste("a".repeat(65));
    await user.keyboard("{Enter}");
    expect(sent).toEqual([]);
    expect(screen.getByRole("alert").textContent).toContain("64 caractères");
    expect(field.getAttribute("aria-invalid")).toBe("true");
    expect(screen.getByRole("textbox", { description: /64 caractères/ })).toBe(field);

    vi.spyOn(navigator, "languages", "get").mockReturnValue(["en-GB"]);
    act(() => { window.dispatchEvent(new Event("languagechange")); });
    expect(screen.getByRole("textbox", { name: "Account name", description: /64 characters/ })).toBe(field);
    expect(document.activeElement).toBe(field);
    await user.keyboard("{Backspace}");
    expect(screen.queryByRole("alert")).toBeNull();
    expect(field.hasAttribute("aria-invalid")).toBe(false);
    expect(field.hasAttribute("aria-describedby")).toBe(false);
    await user.keyboard("{Enter}");
    expect(sent).toEqual([
      { method: "POST", path: "/auth/settings/accounts", body: { provider: "claude", name: "a".repeat(64) } },
    ]);
  });

  it("clears old account errors on provider change or cancel without treating a node refusal as a name error", async () => {
    const sent = node(() => view(), () => Response.json({ error: "Fichier en lecture seule." }, { status: 400 }));
    const user = userEvent.setup();
    await open();
    const add = () => user.click(screen.getByRole("button", { name: "Ajouter un compte" }));
    const submit = () => user.click(screen.getByRole("button", { name: "Ajouter" }));
    await add();
    await submit();
    expect(screen.getByRole("alert")).toBeTruthy();
    await user.selectOptions(screen.getByLabelText("Fournisseur"), "codex");
    expect(screen.queryByRole("alert")).toBeNull();
    await submit();
    await user.click(screen.getByRole("button", { name: "Annuler" }));
    await add();
    expect(screen.queryByRole("alert")).toBeNull();
    expect(sent).toEqual([]);
    const field = screen.getByRole("textbox", { name: "Nom du compte" });
    await user.type(field, "home");
    await submit();
    expect((await screen.findByRole("alert")).textContent).toBe("Fichier en lecture seule.");
    expect(field.hasAttribute("aria-invalid")).toBe(false);
    expect(field.hasAttribute("aria-describedby")).toBe(false);
  });

  it("lists the schedules and removes one after a confirmation", async () => {
    const sent = node(() => view());
    await open("profile");
    const schedule = within(screen.getByRole("listitem", { name: "Résumé du matin" }));
    expect(schedule.getByText(/chaque jour à 8 h 00/)).toBeTruthy();
    expect(schedule.getByText(/jamais/)).toBeTruthy();
    expect(screen.getByText(/demande-la dans la conversation/)).toBeTruthy();
    await userEvent.click(schedule.getByRole("button", { name: "Supprimer" }));
    await userEvent.click(schedule.getByRole("button", { name: "Supprimer la tâche" }));
    expect(sent).toEqual([{ method: "DELETE", path: "/auth/settings/schedules/3", body: undefined }]);
  });

  it("pauses and resumes a task only after confirmation, without replaying missed runs", async () => {
    let enabled = true;
    const sent = node(() => {
      const state = view();
      const task = state.schedules[0]!;
      task.enabled = enabled;
      if (!enabled) task.next_run = null;
      return state;
    }, ({ body }) => {
      enabled = (body as { enabled: boolean }).enabled;
      return new Response(null, { status: 204 });
    });
    await open("profile");
    const task = row("Résumé du matin");
    const path = "/auth/settings/schedules/3";
    await userEvent.click(task.getByRole("button", { name: "Mettre en pause" }));
    expect(task.getByText(/en cours/)).toBeTruthy();
    await userEvent.click(task.getByRole("button", { name: "Annuler" }));
    expect(sent).toEqual([]);
    await userEvent.click(task.getByRole("button", { name: "Mettre en pause" }));
    await userEvent.click(task.getByRole("button", { name: "Confirmer la pause" }));
    expect(sent).toEqual([{ method: "POST", path, body: { enabled: false } }]);
    expect(await task.findByText("En pause")).toBeTruthy();
    expect(task.queryByText(/Prochaine exécution/)).toBeNull();
    expect(task.getByText(/jamais/)).toBeTruthy();
    await userEvent.click(task.getByRole("button", { name: "Reprendre" }));
    expect(task.getByText(/sans rattrapage/)).toBeTruthy();
    expect(sent).toHaveLength(1);
    await userEvent.click(task.getByRole("button", { name: "Confirmer la reprise" }));
    expect(sent[1]).toEqual({ method: "POST", path, body: { enabled: true } });
    expect(await task.findByText(/Prochaine exécution/)).toBeTruthy();
    expect(task.queryByText("En pause")).toBeNull();
  });

  it.each(["success", "failure"])("ignores a late %s from the first of two pauses", async (result) => {
    const morning = view().schedules[0]!;
    const evening = { ...morning, id: 4, title: "Résumé du soir" };
    let release!: () => void;
    const delayed = new Promise<void>((resolve) => { release = resolve; });
    node(async () => {
      const snapshot = view({ schedules: [{ ...morning }, { ...evening }] });
      if (!morning.enabled && evening.enabled) {
        await delayed;
        if (result === "failure") throw new Error("offline");
      }
      return snapshot;
    }, ({ path }) => {
      const task = path === "/auth/settings/schedules/3" ? morning : evening;
      task.enabled = false;
      task.next_run = null;
      return new Response(null, { status: 204 });
    });
    await open("profile");
    for (const { title } of [morning, evening]) {
      await userEvent.click(row(title).getByRole("button", { name: "Mettre en pause" }));
      await userEvent.click(row(title).getByRole("button", { name: "Confirmer la pause" }));
    }
    expect(await row(evening.title).findByText("En pause")).toBeTruthy();
    await act(async () => release());
    expect(screen.getAllByText("En pause")).toHaveLength(2);
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("keeps a pending pause disabled and refreshes the schedule after a section change", async () => {
    const morning = view().schedules[0]!;
    let finish!: () => void;
    const pending = new Promise<void>((resolve) => { finish = resolve; });
    const sent = node(() => view({ schedules: [{ ...morning }] }), async () => {
      await pending;
      morning.enabled = false;
      morning.next_run = null;
      return new Response(null, { status: 204 });
    });
    await open("profile");
    await userEvent.click(row(morning.title).getByRole("button", { name: "Mettre en pause" }));
    await userEvent.click(row(morning.title).getByRole("button", { name: "Confirmer la pause" }));
    await userEvent.click(screen.getByRole("link", { name: "Mes connexions" }));
    const profile = screen.getByRole("link", { name: "Mon profil" });
    await userEvent.click(profile);
    await screen.findByRole("heading", { name: morning.title });
    const pause = await row(morning.title).findByRole("button", { name: "Mettre en pause" });
    expect(pause.matches(":disabled")).toBe(true);
    await userEvent.click(pause);
    expect(sent).toHaveLength(1);
    expect(document.activeElement).toBe(profile);
    await act(async () => finish());
    const resume = await row(morning.title).findByRole("button", { name: "Reprendre" });
    expect(resume.matches(":disabled")).toBe(false);
    expect(document.activeElement).toBe(profile);
    expect(row(morning.title).getByText("En pause")).toBeTruthy();
  });

  it("resumes an account sign-in and polls after the owner visits the chat", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    let finish!: () => void;
    const pending = new Promise<void>((resolve) => { finish = resolve; });
    let signIn: Account["sign_in"];
    const sent = node(() => {
      const state = view();
      if (signIn) state.accounts[1] = account("work", { sign_in: signIn, signed_in: signIn.state === "done" });
      return state;
    }, async () => {
      await pending;
      signIn = { state: "waiting", paste: false, code: "WXYZ-1234", url: "https://auth.example.com/device" };
      return new Response(null, { status: 204 });
    });
    await open();
    await act(async () => {
      const socket = FakeSocket.last();
      socket.open();
      socket.receive({ type: "hello", log_id: "main", last_seq: 0, thread: 1 });
    });
    await userEvent.click(row("work").getByRole("button", { name: "Se connecter" }));
    await userEvent.click(screen.getByRole("link", { name: "Retour à la conversation" }));
    await userEvent.click(screen.getByRole("link", { name: "Mes connexions" }));
    await screen.findByRole("heading", { name: "work" });
    const start = row("work").queryByRole("button", { name: "Se connecter" });
    expect(start === null || start.matches(":disabled")).toBe(true);
    expect(row("claude").getByRole("button", { name: "Se connecter" }).matches(":disabled")).toBe(false);
    await act(async () => finish());
    expect(await row("work").findByText("WXYZ-1234")).toBeTruthy();
    signIn = { state: "done", paste: false };
    await act(() => vi.advanceTimersByTimeAsync(2_100));
    expect(row("work").getByText("Connexion réussie.")).toBeTruthy();
    expect(row("work").queryByText("WXYZ-1234")).toBeNull();
    expect(sent).toHaveLength(1);
  });

  it("cancels older settings reads when changing sections", async () => {
    let finish!: () => void;
    const pending = new Promise<void>((resolve) => { finish = resolve; });
    let older: AbortSignal | null | undefined;
    node(async (signal) => {
      if (location.pathname === "/connections") {
        older = signal;
        await pending;
        return view({ schedules: [] });
      }
      return view();
    });
    try {
      await open("profile");
      await userEvent.click(screen.getByRole("link", { name: "Mes connexions" }));
      expect(older?.aborted).toBe(false);
      await userEvent.click(screen.getByRole("link", { name: "Mon profil" }));
      expect(older?.aborted).toBe(true);
    } finally {
      await act(async () => finish());
    }
    expect(await screen.findByRole("heading", { name: "Résumé du matin" })).toBeTruthy();
  });

  it("does not fetch or restore old settings when a change finishes after sign-out", async () => {
    let finish!: () => void;
    const pending = new Promise<void>((resolve) => { finish = resolve; });
    let reads = 0;
    node(() => {
      reads += 1;
      return view();
    }, async () => {
      await pending;
      return new Response(null, { status: 204 });
    });
    await open();
    await userEvent.click(row("work").getByRole("button", { name: "Se connecter" }));
    act(() => {
      history.pushState(null, "", "/sign-in");
      window.dispatchEvent(new PopStateEvent("popstate"));
    });
    expect(screen.getByRole("heading", { name: "Connexion" })).toBeTruthy();
    expect(reads).toBe(1);
    await act(async () => finish());
    expect(reads).toBe(1);
    expect(screen.queryByRole("heading", { name: "work" })).toBeNull();
  });

  it("keeps a refused task paused and shows the reason under that task", async () => {
    node(() => {
      const state = view();
      state.schedules[0]!.enabled = false;
      state.schedules[0]!.next_run = null;
      return state;
    }, () => Response.json({ error: "Règle invalide." }, { status: 400 }));
    await open("profile");
    const task = row("Résumé du matin");
    await userEvent.click(task.getByRole("button", { name: "Reprendre" }));
    await userEvent.click(task.getByRole("button", { name: "Confirmer la reprise" }));
    expect((await task.findByRole("alert")).textContent).toBe("Règle invalide.");
    expect(task.getByText("En pause")).toBeTruthy();
  });

  it("changes the password only when both new ones agree", async () => {
    const sent = node(() => view());
    await open("administration");
    await userEvent.type(screen.getByLabelText("Mot de passe actuel"), "the old password");
    await userEvent.type(screen.getByLabelText("Nouveau mot de passe"), "a longer passphrase");
    await userEvent.type(screen.getByLabelText("Nouveau mot de passe, encore une fois"), "another passphrase");
    await userEvent.click(screen.getByRole("button", { name: "Changer le mot de passe" }));
    expect(screen.getByRole("alert").textContent).toContain("différents");
    expect(sent).toEqual([]);
    const again = screen.getByLabelText("Nouveau mot de passe, encore une fois");
    await userEvent.clear(again);
    await userEvent.type(again, "a longer passphrase");
    await userEvent.click(screen.getByRole("button", { name: "Changer le mot de passe" }));
    expect(sent).toEqual([
      {
        method: "POST",
        path: "/auth/settings/password",
        body: { current: "the old password", new: "a longer passphrase", again: "a longer passphrase" },
      },
    ]);
    expect(await screen.findByText(/Mot de passe changé/)).toBeTruthy();
  });

  it("says why the password cannot change here", async () => {
    node(() => view({ password: { change: false, reason: "Le mot de passe vient d'une variable." } }));
    await open("administration");
    expect(screen.getByText("Le mot de passe vient d'une variable.")).toBeTruthy();
    expect(screen.queryByLabelText("Mot de passe actuel")).toBeNull();
  });
});
