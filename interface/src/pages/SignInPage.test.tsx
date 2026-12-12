import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { LanguageProvider } from "../Language";
import { SignInPage } from "./SignInPage";

describe("choosing where to sign in", () => {
  afterEach(() => {
    vi.restoreAllMocks();
    history.replaceState(null, "", "/");
  });

  it.each([
    ["en", "Password", "AI provider", "Which address should I use?", "local server", "Remote node"],
    ["fr", "Mot de passe", "fournisseur d’IA", "Quelle adresse utiliser ?", "serveur local", "Nœud distant"],
  ])("explains where to sign in (%s)", async (language, password, hint, title, local, remote) => {
    vi.spyOn(navigator, "languages", "get").mockReturnValue([language]);
    history.replaceState(null, "", "/sign-in?next=not-for-display#private-fragment");
    render(<LanguageProvider><SignInPage error="" /></LanguageProvider>);

    const field = screen.getByLabelText<HTMLInputElement>(password);
    const help = document.getElementById(field.getAttribute("aria-describedby") ?? "")?.textContent ?? "";
    expect(help).toContain(location.origin);
    expect(help).toContain(hint);
    const user = userEvent.setup();
    const submit = vi.fn((event: Event) => event.preventDefault());
    field.form!.addEventListener("submit", submit);
    await user.type(field, "example");
    const summary = screen.getByText(title);
    const details = summary.closest("details");
    expect(details?.open).toBe(false);
    await user.click(summary);
    expect(details?.open).toBe(true);
    expect(details?.textContent).toContain(local);
    expect(details?.textContent).toContain(remote);
    expect(details?.textContent).toContain("Fronde Central");
    expect(submit).not.toHaveBeenCalled();
    expect(document.body.textContent).not.toMatch(/not-for-display|private-fragment|example/);
    expect([...new FormData(field.form!).keys()]).toEqual(["password"]);
    expect(field.value).toBe("example");
  });
});
