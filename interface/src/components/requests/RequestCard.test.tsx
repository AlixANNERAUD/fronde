import { act, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { LanguageProvider } from "../../Language";
import type { RequestItem } from "../../model/chat";
import type { Card, ClientMsg, Outcome } from "../../protocol/generated";
import { linkOf } from "./common";
import { RequestCard } from "./RequestCard";

const item = (card: Card, more: Partial<RequestItem> = {}): RequestItem => ({
  kind: "request",
  id: 7,
  card,
  from: undefined,
  server: false,
  wokenBy: undefined,
  carries: 0,
  outcome: null,
  refusal: undefined,
  by: undefined,
  ...more,
});

function show(card: Card, more: Partial<RequestItem> = {}, delivered = true) {
  const send = vi.fn((_message: ClientMsg) => delivered);
  const view = render(<RequestCard item={item(card, more)} open send={send} />, { wrapper: LanguageProvider });
  const answered = () => send.mock.calls.at(-1)?.[0];
  return { send, answered, ...view };
}

const button = (name: string) => screen.getByRole("button", { name });

const PERMISSION: Card = {
  kind: "permission",
  title: "Lancer une commande",
  tool: "execute",
  body: "1\n2\n3\n4\n5\n6\n7\n8",
  options: [
    { id: "yes", kind: "allow_once" },
    { id: "no", kind: "reject_once", detail: "Ne rien lancer" },
  ],
  truncated: true,
};

const FORM: Card = {
  kind: "form",
  message: "Quelques précisions.",
  fields: [
    {
      type: "choice",
      key: "app",
      header: "Appli",
      question: "Laquelle ?",
      options: [{ label: "Mealie", recommended: true, preview: "aperçu" }, { label: "Seerr" }],
      multi: false,
      other: true,
      required: true,
    },
    { type: "text", key: "mail", title: "Adresse", format: "email", required: false },
    { type: "number", key: "n", title: "Nombre", integer: true, required: false },
    { type: "toggle", key: "on", title: "Activer", default: true },
    { type: "secret", key: "token", title: "Jeton", required: true },
  ],
};

describe("permission card", () => {
  afterEach(() => {
    vi.restoreAllMocks();
  });

  it.each([
    ["Autoriser une fois", "Allow once", "Read:A"],
    ["Toujours autoriser", "Always allow", "Read:B"],
    ["Refuser", "Deny once", "Read:C"],
    ["Toujours refuser", "Always deny", "Read:D"],
  ])("keeps the focused choice and its ID when translating %s", async (fr, en, choice) => {
    const languages = vi.spyOn(navigator, "languages", "get").mockReturnValue(["fr"]);
    const { send } = show({
      kind: "permission",
      tool: "read",
      title: "Lire notes.txt",
      options: [
        { id: "Read:A", kind: "allow_once" },
        { id: "Read:B", kind: "allow_always", detail: "Pour cette session" },
        { id: "Read:C", kind: "reject_once" },
        { id: "Read:D", kind: "reject_always" },
      ],
    });
    const focused = button(fr);
    focused.focus();
    languages.mockReturnValue(["en-GB"]);
    act(() => { window.dispatchEvent(new Event("languagechange")); });
    expect(button(en)).toBe(focused);
    expect(document.activeElement).toBe(focused);
    expect(screen.getByText("Lire notes.txt")).toBeTruthy();
    expect(screen.getByText("« Pour cette session »")).toBeTruthy();
    expect(send).not.toHaveBeenCalled();
    await userEvent.keyboard("{Enter}");
    expect(send.mock.calls).toEqual([[{ type: "answer", id: 7, response: { type: "permission", choice } }]]);
    expect(button(en).hasAttribute("disabled")).toBe(true);
  });

  it("offers one button per option, then waits for the server", async () => {
    const { answered } = show(PERMISSION);
    expect(screen.getByText("Commande")).toBeTruthy();
    expect(screen.getByText("Afficher tout (8 lignes)")).toBeTruthy();
    expect(screen.getByText("« Ne rien lancer »")).toBeTruthy();
    expect(screen.getByRole("note").textContent).toContain("Texte tronqué");
    await userEvent.click(button("Autoriser une fois"));
    expect(answered()).toEqual({ type: "answer", id: 7, response: { type: "permission", choice: "yes" } });
    expect(button("Refuser").hasAttribute("disabled")).toBe(true);
  });

  it.each(["fr", "en"])("keeps explicit server labels in %s", async (language) => {
    vi.spyOn(navigator, "languages", "get").mockReturnValue([language]);
    const { answered } = show({
      kind: "permission",
      title: "Lancer une commande dans un dossier",
      options: [
        { id: "once", kind: "allow_once", label: "Cette fois" },
        { id: "always", kind: "allow_always", label: "Toujours pour ce dossier" },
        { id: "no", kind: "reject_once", label: "Refuser" },
      ],
    });
    expect(screen.getAllByRole("button").map((b) => b.textContent)).toEqual([
      "Cette fois", "Toujours pour ce dossier", "Refuser",
    ]);
    await userEvent.click(button("Toujours pour ce dossier"));
    expect(answered()).toEqual({ type: "answer", id: 7, response: { type: "permission", choice: "always" } });
  });

  it("says how it ended, and who answered", () => {
    show(PERMISSION, { outcome: { type: "expired" }, by: "sam" });
    expect(screen.getByText("Expirée, refusée")).toBeTruthy();
    expect(screen.getByText("par sam")).toBeTruthy();
    expect(screen.queryByRole("button")).toBeNull();
  });
});

describe("form card with a body", () => {
  const PROPOSAL: Card = {
    kind: "form",
    message: "skills/monthly-review/SKILL.md",
    body: "+Review the statement\n-Skip it",
    fields: [],
    submit: "Approuver",
  };

  it("shows a proposal's path and body as left-to-right preformatted text", async () => {
    const { answered, container } = show(PROPOSAL);
    expect(screen.getByText("Proposition")).toBeTruthy();
    expect(screen.getByText("skills/monthly-review/SKILL.md")).toBeTruthy();
    const pre = container.querySelector("pre");
    expect(pre?.textContent).toBe("+Review the statement\n-Skip it");
    expect(pre?.getAttribute("dir")).toBe("ltr");
    expect(pre?.className).toContain("unicode-bidi:bidi-override");
    await userEvent.click(button("Approuver"));
    expect(answered()).toEqual({ type: "answer", id: 7, response: { type: "form", values: {} } });
  });

  it("keeps the path and the body once the proposal is closed", () => {
    const { container } = show(PROPOSAL, { outcome: { type: "declined" }, by: "sam" });
    expect(screen.getByText("Proposition")).toBeTruthy();
    expect(screen.getByText("skills/monthly-review/SKILL.md")).toBeTruthy();
    expect(container.querySelector("pre")?.textContent).toBe("+Review the statement\n-Skip it");
    expect(screen.getByText("Refusée")).toBeTruthy();
    expect(screen.queryByRole("button")).toBeNull();
  });

  it("shows no preformatted text for a form without a body", () => {
    const { container } = show({ kind: "form", message: "Un mot.", fields: [FORM.fields[3]!] });
    expect(container.querySelector("pre")).toBeNull();
    expect(screen.getByText("Un mot.")).toBeTruthy();
    expect(screen.getByText("Question de Fronde")).toBeTruthy();
  });

  it("shows no preformatted text for a closed form without a body", () => {
    const { container } = show({ kind: "form", message: "Un mot.", fields: [] }, { outcome: { type: "declined" } });
    expect(container.querySelector("pre")).toBeNull();
    expect(screen.getByText("Un mot.")).toBeTruthy();
    expect(screen.getByText("Refusée")).toBeTruthy();
  });
});

describe("form card", () => {
  it("shows a sign-in button that names the host and opens the HTTPS page in a new tab", () => {
    const url = "https://example.org/sign-in";
    show({
      kind: "form",
      fields: [],
      message: "Saisis le code ABCD-EFGH sur la page de connexion.",
      submit: "J'ai saisi le code",
      url,
    });
    const link = screen.getByRole("link", { name: "Ouvrir example.org" });
    expect(link.getAttribute("href")).toBe(url);
    expect(link.getAttribute("target")).toBe("_blank");
    expect(link.getAttribute("rel")).toBe("noopener noreferrer");
  });

  it("shows no link when the form has no url", () => {
    show(FORM);
    expect(screen.queryByRole("link")).toBeNull();
  });

  it("says what is wrong, then sends every field at once", async () => {
    const { send, answered, container } = show(FORM);
    await userEvent.click(button("Envoyer"));
    expect(screen.getByRole("alert").textContent).toBe("Réponds à cette question.");
    expect(send).not.toHaveBeenCalled();

    await userEvent.click(screen.getByRole("radio", { name: "Mealie" }));
    expect(screen.getAllByText("aperçu")).toHaveLength(2);
    await userEvent.type(screen.getByRole("textbox", { name: /Adresse/ }), "alix@");
    await userEvent.type(screen.getByRole("textbox", { name: /Nombre/ }), "1,000");
    await userEvent.click(button("Envoyer"));
    expect(screen.getByRole("alert").textContent).toContain("Nombre ambigu");

    await userEvent.clear(screen.getByRole("textbox", { name: /Nombre/ }));
    await userEvent.type(screen.getByRole("textbox", { name: /Nombre/ }), "12");
    await userEvent.click(button("Envoyer"));
    expect(screen.getByRole("alert").textContent).toBe("Adresse e-mail invalide.");
    await userEvent.type(screen.getByRole("textbox", { name: /Adresse/ }), "example.org");
    await userEvent.click(button("Envoyer"));
    expect(screen.getByRole("alert").textContent).toBe("Saisis ce secret.");

    const secret = container.querySelector<HTMLInputElement>('input[type="password"]');
    if (!secret) throw new Error("no masked box");
    await userEvent.type(secret, "hunter2{Enter}");
    expect(answered()).toEqual({
      type: "answer",
      id: 7,
      response: {
        type: "form",
        values: {
          app: { selected: ["Mealie"] },
          mail: "alix@example.org",
          n: 12,
          on: true,
          token: { secret: "hunter2" },
        },
      },
    });
    expect(secret.value).toBe("");
  });

  it("takes « Autre » and a note, and drops a note taken away", async () => {
    const { answered } = show({ kind: "form", fields: [FORM.fields[0]!] });
    await userEvent.click(screen.getByRole("radio", { name: "Autre" }));
    await userEvent.type(screen.getByRole("textbox", { name: "Autre réponse" }), "Paperless");
    await userEvent.click(button("Ajouter une précision"));
    await userEvent.type(screen.getByRole("textbox", { name: "Précision" }), "le soir");
    await userEvent.click(button("Retirer la précision"));
    await userEvent.click(button("Envoyer"));
    expect(answered()).toMatchObject({
      response: { values: { app: { selected: [], other: "Paperless" } } },
    });
    expect(JSON.stringify(answered())).not.toContain("le soir");
  });

  it("is answered with the keyboard alone", async () => {
    const { answered } = show({ kind: "form", fields: [FORM.fields[0]!] });
    await userEvent.tab();
    await userEvent.keyboard(" {ArrowDown}{Enter}");
    expect(answered()).toMatchObject({ response: { values: { app: { selected: ["Seerr"] } } } });
  });

  it("takes several picks, and previews the last one ticked", async () => {
    const choice = FORM.fields[0]!;
    if (choice.type !== "choice") throw new Error("not a choice");
    const { answered } = show({ kind: "form", fields: [{ ...choice, multi: true }] });
    expect(screen.getByText("Choisis une option pour voir l'aperçu.")).toBeTruthy();
    await userEvent.click(screen.getByRole("checkbox", { name: "Seerr" }));
    await userEvent.click(screen.getByRole("checkbox", { name: "Mealie" }));
    expect(screen.getAllByText("aperçu")).toHaveLength(2);
    await userEvent.click(button("Envoyer"));
    expect(answered()).toMatchObject({ response: { values: { app: { selected: ["Mealie", "Seerr"] } } } });
  });

  it("picks the card's default, and sends the lifetime chosen instead", async () => {
    const form: Card = {
      kind: "form",
      fields: [
        { type: "secret", key: "credential", title: "Jeton", required: true },
        {
          type: "choice",
          key: "lifetime",
          question: "Durée de conservation",
          options: [{ label: "24 h" }, { label: "30 jours" }, { label: "Toujours" }],
          multi: false,
          other: false,
          required: true,
          note: false,
          default: "30 jours",
        },
      ],
    };
    const chosen = (label: string) => screen.getByRole<HTMLInputElement>("radio", { name: label }).checked;
    const { answered } = show(form);
    expect(chosen("30 jours")).toBe(true);
    expect(chosen("Toujours")).toBe(false);
    await userEvent.type(screen.getByLabelText("Jeton"), "token");
    await userEvent.click(screen.getByRole("radio", { name: "24 h" }));
    await userEvent.click(button("Envoyer"));
    expect(answered()).toMatchObject({ response: { values: { lifetime: { selected: ["24 h"] } } } });
  });

  it("waits for the socket", () => {
    render(<RequestCard item={item(FORM)} open={false} send={() => false} />);
    expect(button("Envoyer").hasAttribute("disabled")).toBe(true);
    expect(button("Refuser").hasAttribute("disabled")).toBe(true);
  });

  it("names an outside asker and where the answer goes", () => {
    show(
      { kind: "form", fields: [FORM.fields[1]!], during: [{ by: "client", name: "Codex" }] },
      { from: "github", server: true },
    );
    expect(screen.getByText("Question de « github » (serveur MCP)")).toBeTruthy();
    expect(screen.getByText("Pendant un appel de « Codex » (client MCP)")).toBeTruthy();
    expect(screen.getByRole("note").textContent).toContain("est envoyé à « github » (serveur MCP)");
  });

  it("shows the server's refusal and the closed answer", () => {
    show(FORM, { refusal: "Cette demande est close." });
    expect(screen.getByRole("alert").textContent).toBe("Cette demande est close.");
    show(FORM, { outcome: { type: "answered", summary: "Mealie" } });
    expect(screen.getByText("Réponse : Mealie")).toBeTruthy();
  });
});

describe("secret card", () => {
  const SECRET: Card = {
    kind: "secret",
    label: "Mot de passe",
    reason: "Pour lire ton agenda.",
    url: "https://cloud.example.org/settings",
    remember: { name: "agenda", origin: "https://cloud.example.org", replaces: true },
  };
  const box = () => screen.getByLabelText("Mot de passe") as HTMLInputElement;

  const radio = (name: string) => screen.getByRole("radio", { name }) as HTMLInputElement;

  it.each(["", "sample value"])("lets Enter on Show and Hide change only visibility (%j)", async (value) => {
    const { send } = show(SECRET);
    const person = userEvent.setup();
    const input = box();
    input.focus();
    if (value) await person.keyboard(value);
    await person.tab();
    const visibility = button("Afficher");
    expect(document.activeElement).toBe(visibility);

    for (const [label, type] of [["Masquer", "text"], ["Afficher", "password"]] as const) {
      await person.keyboard("{Enter}");
      expect(send).not.toHaveBeenCalled();
      expect(screen.queryByRole("alert")).toBeNull();
      expect(input.type).toBe(type);
      expect(input.value).toBe(value);
      expect(document.activeElement).toBe(button(label));
    }
  });

  it("links to the https page, masks the box and keeps the secret only when asked", async () => {
    const { answered } = show(SECRET);
    const link = screen.getByRole("link", { name: "Ouvrir cloud.example.org" });
    expect(link.getAttribute("rel")).toBe("noopener noreferrer");
    expect(box().type).toBe("password");
    expect(box().autocomplete).toBe("new-password");
    await userEvent.click(button("Enregistrer"));
    expect(screen.getByRole("alert").textContent).toBe("Saisis le secret, ou refuse la demande.");
    await userEvent.type(box(), "hunter2");
    expect(screen.getByRole("group", { name: "Durée de conservation" })).toBeTruthy();
    expect(radio("Cette conversation, 1 h").checked).toBe(true);
    await userEvent.click(radio("Toujours pour https://cloud.example.org"));
    expect(screen.getByText(/Remplace le secret « agenda »/)).toBeTruthy();
    await userEvent.click(button("Enregistrer"));
    expect(answered()).toEqual({
      type: "answer",
      id: 7,
      response: { type: "secret", value: "hunter2", keep: "stored" },
    });
    expect(box().value).toBe("");
  });

  it.each([
    ["Cette conversation, 1 h", "conversation"],
    ["Aujourd'hui, 24 h", "day"],
    ["30 jours pour https://cloud.example.org", "month"],
    ["Toujours pour https://cloud.example.org", "stored"],
  ])("answers with the lifetime picked: %s", async (name, keep) => {
    const { answered } = show(SECRET);
    await userEvent.type(box(), "hunter2");
    await userEvent.click(radio(name));
    await userEvent.click(button("Enregistrer"));
    expect(answered()).toEqual({
      type: "answer",
      id: 7,
      response: { type: "secret", value: "hunter2", keep },
    });
  });

  it("names the origin on the choices kept for this conversation", async () => {
    const { answered } = show({ ...SECRET, remember: undefined, origin: "https://bank.example" });
    expect(screen.getByText(/saisi seulement sur https:\/\/bank\.example/)).toBeTruthy();
    expect(radio("Cette conversation, 1 h pour https://bank.example").checked).toBe(true);
    await userEvent.type(box(), "hunter2");
    await userEvent.click(radio("Aujourd'hui, 24 h pour https://bank.example"));
    await userEvent.click(button("Enregistrer"));
    expect(answered()).toMatchObject({ response: { type: "secret", keep: "day" } });
  });

  it("offers the sealed lifetimes only where the card offers to remember", () => {
    show({ ...SECRET, remember: undefined });
    expect(screen.getAllByRole("radio")).toHaveLength(2);
    expect(screen.queryByRole("radio", { name: /jours|Toujours/ })).toBeNull();
    expect(screen.queryByText(/Remplace le secret/)).toBeNull();
  });

  it("moves through the lifetimes with the keyboard", async () => {
    show(SECRET);
    radio("Cette conversation, 1 h").focus();
    await userEvent.keyboard("{ArrowDown}");
    expect(radio("Aujourd'hui, 24 h").checked).toBe(true);
  });

  it("says how long a closed card kept it", () => {
    show(SECRET, { outcome: { type: "saved", kept: "month" } });
    expect(screen.getByText("Gardé 30 jours pour https://cloud.example.org")).toBeTruthy();
  });

  it("keeps what was typed when the answer did not go out", async () => {
    show(SECRET, {}, false);
    await userEvent.type(box(), "hunter2{Enter}");
    expect(screen.getByRole("alert").textContent).toBe("Connexion perdue, réessaie.");
    expect(box().value).toBe("hunter2");
  });

  it("gives no link to anything but a plain https address", () => {
    expect(linkOf("https://example.org/a?b")).toEqual({
      href: "https://example.org/a?b",
      host: "example.org",
    });
    for (const url of [
      "http://example.org",
      "javascript:alert(1)",
      "https://user@example.org",
      "https:///path",
      "https://exa mple.org",
      "https://example.org\\evil.example",
    ]) {
      expect(linkOf(url)).toBeUndefined();
    }
  });

  it("never shows the secret once closed", () => {
    const outcome: Outcome = { type: "saved", kept: "stored", new_key: "file" };
    show(SECRET, { outcome });
    expect(screen.getByText("Gardé pour https://cloud.example.org")).toBeTruthy();
    expect(screen.getByText("clé maîtresse créée : fichier")).toBeTruthy();
    expect(document.querySelector("input")).toBeNull();
  });
});

describe("browser install card", () => {
  const card = (url: string): Card => ({ kind: "form", message: "Fronde a besoin de ton navigateur.", fields: [], url });
  const agent = (value: string) => vi.spyOn(navigator, "userAgent", "get").mockReturnValue(value);
  const link = (name: string) => screen.queryByRole("link", { name });
  const firefox = "Mozilla/5.0 (X11; Linux x86_64; rv:140.0) Gecko/20100101 Firefox/140.0";

  it("installs the package in Firefox, and pairs from a form of the node", async () => {
    agent(firefox);
    const { answered, container } = show(card("/auth/browser/setup"));
    expect(link("Installer pour Firefox ou Zen")?.getAttribute("href")).toBe("/auth/browser/fronde.xpi");
    expect(link("Voir les étapes")).toBeNull();
    const form = container.querySelector("form");
    expect([form?.getAttribute("method"), form?.getAttribute("action")]).toEqual(["post", "/auth/browser/pair"]);
    expect(button("Appairer ce navigateur").getAttribute("type")).toBe("submit");
    await userEvent.click(button("Plus tard"));
    expect(answered()).toEqual({ type: "answer", id: 7, response: { type: "decline" } });
  });

  it("gives the manual steps in Chrome and Edge, and without a package", () => {
    agent("Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0 Safari/537.36");
    const chrome = show(card("/auth/browser/setup"));
    expect(link("Installer pour Firefox ou Zen")).toBeNull();
    expect(screen.getByText(/pas encore publiée sur le Chrome Web Store/)).toBeTruthy();
    expect(link("Voir les étapes")?.getAttribute("href")).toBe("/auth/browser/setup");
    chrome.unmount();

    agent(firefox);
    show(card("/auth/browser/setup?package=none"));
    expect(link("Installer pour Firefox ou Zen")).toBeNull();
    expect(link("Voir les étapes")).not.toBeNull();
  });

  it("says that the browser is connected once closed", () => {
    show(card("/auth/browser/setup"), { outcome: { type: "answered", summary: "" } });
    expect(screen.getByText("Navigateur connecté")).toBeTruthy();
    expect(screen.queryByRole("button")).toBeNull();
  });
});
