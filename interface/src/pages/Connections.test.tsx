import { act, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { App } from "../App";
import { FakeSocket } from "../test-socket";

describe("connections", () => {
  beforeEach(() => FakeSocket.install());
  afterEach(() => vi.unstubAllGlobals());

  it("lists configured services from the simple conversation", async () => {
    const load = vi.fn(async (path: string) =>
      path === "/auth/services"
        ? Response.json([{ name: "calendar", origins: ["https://calendar.example.test"] }])
        : Response.json({ peers: [], links: [], can_open: true }),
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

  it("says when no services are configured", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async (path: string) =>
        Response.json(path === "/auth/services" ? [] : { peers: [], links: [], can_open: true }),
      ),
    );
    history.pushState(null, "", "/connections");
    render(<App />);
    expect(await screen.findByText("Aucun service configuré.")).toBeTruthy();
  });
});
