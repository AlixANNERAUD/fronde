import { act, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { App } from "../App";
import { entry } from "../test-messages";
import { FakeSocket } from "../test-socket";

const id = "8393baf3b14e48a4a8f291a112a1940b";
const metadata = { id, title: "Budget de novembre", at: "2026-12-01T10:00:00Z" };

describe("documents", () => {
  beforeEach(() => FakeSocket.install());
  afterEach(() => vi.unstubAllGlobals());

  it("opens a report from the simple conversation and lists it in Documents", async () => {
    const load = vi.fn(async (path: string) => {
      if (path === "/auth/reports") return Response.json([metadata]);
      expect(path).toBe("/auth/reports/" + id);
      return Response.json({
        report: metadata,
        markdown: [
          "## Résultat",
          "",
          "| Courses |",
          "| --- |",
          "| 12 € |",
          "",
          "<img src=x onerror=alert(1)>",
          "",
          "[Invalide](javascript:alert(1))",
          "",
          "![Graphique](https://example.test/chart.png)",
        ].join("\n"),
      });
    });
    vi.stubGlobal("fetch", load);
    history.pushState(null, "", "/");
    render(<App />);
    await act(async () => {
      const socket = FakeSocket.last();
      socket.open();
      socket.receive({ type: "hello", log_id: "main", last_seq: 0, thread: 1, simple: true });
      socket.receive(entry(1, { type: "report", id, title: metadata.title }));
    });

    expect(await screen.findByRole("link", { name: "Documents" })).toBeTruthy();
    await userEvent.click(screen.getByRole("link", { name: metadata.title }));
    expect(location.pathname).toBe("/documents/" + id);
    expect(await screen.findByRole("heading", { name: "Résultat" })).toBeTruthy();
    expect(within(screen.getByRole("table")).getByRole("cell", { name: "12 €" })).toBeTruthy();
    expect(screen.getAllByRole("img")).toHaveLength(1);
    expect(screen.getByRole("img", { name: "Graphique" }).getAttribute("src")).toBe("https://example.test/chart.png");
    expect(screen.getByText("Invalide").getAttribute("href")).not.toContain("javascript:");

    await userEvent.click(screen.getByRole("link", { name: "Retour aux documents" }));
    expect(await screen.findByRole("link", { name: /Budget de novembre/ })).toBeTruthy();
    await userEvent.click(screen.getByRole("link", { name: "Retour à la conversation" }));
    expect(await screen.findByRole("textbox", { name: "Message" })).toBeTruthy();
  });

  it("says when no reports have been published", async () => {
    vi.stubGlobal("fetch", vi.fn(async () => Response.json([])));
    history.pushState(null, "", "/documents");
    render(<App />);
    expect(await screen.findByText("Aucun document publié.")).toBeTruthy();
  });
});
