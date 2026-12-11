import { act, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { App } from "../App";
import { FakeSocket } from "../test-socket";

function node(path: string) {
  return path === "/auth/settings"
    ? Response.json({ accounts: [], schedules: [], password: { change: false }, restart_needed: false })
    : Response.json({ peers: [], links: [], can_open: true });
}

describe("connections", () => {
  beforeEach(() => FakeSocket.install());
  afterEach(() => vi.unstubAllGlobals());

  it("lists configured services from the simple conversation", async () => {
    const load = vi.fn(async (path: string) =>
      path === "/auth/services"
        ? Response.json([{ name: "calendar", origins: ["https://calendar.example.test"] }])
        : node(path),
    );
    vi.stubGlobal("fetch", load);
    history.pushState(null, "", "/");
    render(<App />);
    await act(async () => {
      const socket = FakeSocket.last();
      socket.open();
      socket.receive({ type: "hello", log_id: "main", last_seq: 0, thread: 1, simple: true });
    });

    await userEvent.click(screen.getByRole("link", { name: "Mes connexions" }));
    expect(location.pathname).toBe("/connections");
    expect(await screen.findByRole("heading", { name: "calendar" })).toBeTruthy();
    expect(screen.getByText("https://calendar.example.test")).toBeTruthy();
    expect(screen.getByRole("link", { name: "Navigateurs" }).getAttribute("href")).toBe("/auth/browser");
    expect(load).toHaveBeenCalledWith("/auth/services", { signal: expect.any(AbortSignal) });
  });

  it("says how long each credential lasts", async () => {
    const origin = "https://shop.example.test";
    const credentials = [
      { origin, kind: "headers", status: "kept", in_memory: false },
      { origin, kind: "browser_cookies", status: "kept", expires_at: "2027-01-09T12:00:00Z", in_memory: false },
      { origin: "https://api.example.test", kind: "headers", status: "gone", in_memory: false },
      { origin: "https://api.example.test", kind: "browser_cookies", status: "expired", in_memory: false },
    ];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (path: string) =>
        path === "/auth/services"
          ? Response.json([{ name: "shop", origins: [origin, "https://api.example.test"], credentials }])
          : node(path),
      ),
    );
    history.pushState(null, "", "/connections");
    render(<App />);
    expect(await screen.findByText("Identifiant : sans expiration")).toBeTruthy();
    expect(screen.getByText(/^Cookies du navigateur : expire le .*2027/)).toBeTruthy();
    expect(screen.getByText("Identifiant : perdu au redémarrage, à ressaisir")).toBeTruthy();
    expect(screen.getByText("Cookies du navigateur : expirés, à ressaisir")).toBeTruthy();
  });

  it("says when no services are configured", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async (path: string) =>
        path === "/auth/services" ? Response.json([]) : node(path),
      ),
    );
    history.pushState(null, "", "/connections");
    render(<App />);
    expect(await screen.findByText("Aucun service configuré.")).toBeTruthy();
  });
});
