import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import type { Send } from "../page";
import { RowView } from "./Rows";

const unusedSend: Send = () => true;

describe("RowView", () => {
  it("keeps a team's replacement reply quotable without including its status", () => {
    const { container } = render(
      <RowView
        item={{
          kind: "team_result",
          status: "Vérifié par un second modèle",
          replacement: "**Réponse corrigée**",
        }}
        open
        send={unusedSend}
      />,
    );
    const reply = screen.getByText("Réponse corrigée");
    expect(reply.tagName).toBe("STRONG");
    expect(reply.closest("[data-quotable]")?.textContent).toBe("Réponse corrigée");
    const status = screen.getByText("Vérifié par un second modèle");
    expect(status.tagName).toBe("P");
    expect(status.className).toContain("text-center");
    expect(container.querySelectorAll("[data-quotable]")).toHaveLength(1);
  });

  it("renders only the status line when a team result has no replacement", () => {
    const { container } = render(
      <RowView
        item={{
          kind: "team_result",
          status: "Non vérifié par un second modèle",
          replacement: undefined,
        }}
        open
        send={unusedSend}
      />,
    );
    const status = screen.getByText("Non vérifié par un second modèle");
    expect(status.tagName).toBe("P");
    expect(status.className).toContain("text-center");
    expect(container.querySelector("[data-quotable]")).toBeNull();
  });
});
