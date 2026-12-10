// The thread list: the sub-agents of a thread fold behind a button.

import { act, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { App } from "../App";
import { hello, summary } from "../test-messages";
import { FakeSocket } from "../test-socket";

describe("the thread list", () => {
  beforeEach(() => FakeSocket.install());
  afterEach(() => {
    vi.unstubAllGlobals();
    localStorage.clear();
  });

  it("folds the sub-agents behind a button, with their count", async () => {
    history.pushState(null, "", "/threads");
    render(<App />);
    await act(async () => FakeSocket.last().open());
    await act(async () => {
      FakeSocket.last().receive(hello(1, "main", 0));
      FakeSocket.last().receive({
        type: "threads",
        threads: [
          summary(1, "Fronde", "09:00"),
          summary(2, "Garage", "11:00"),
          summary(3, "Devis", "10:00", { parent: 2 }),
          summary(4, "Peinture", "08:00", { parent: 2 }),
        ],
      });
      await new Promise((resolve) => setTimeout(resolve, 20));
    });

    const unfold = screen.getByRole("button", { name: "Afficher les sous-agents" });
    expect(unfold.getAttribute("aria-expanded")).toBe("false");
    expect(screen.getByRole("link", { name: /Garage.*2 sous-agents/ })).toBeTruthy();
    expect(screen.queryByRole("link", { name: /Devis/ })).toBeNull();

    await userEvent.click(unfold);
    const fold = screen.getByRole("button", { name: "Masquer les sous-agents" });
    expect(fold.getAttribute("aria-expanded")).toBe("true");
    expect(screen.getByRole("link", { name: /Devis/ })).toBeTruthy();
    expect(screen.queryByRole("link", { name: /2 sous-agents/ })).toBeNull();
  });
});
