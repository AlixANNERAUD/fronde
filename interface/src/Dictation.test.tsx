// @vitest-environment-options {"url":"https://fronde.test/"}
// Synthetic recognition only. The app never gets a microphone or a real speech service.
import { act, fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { App } from "./App";
import { messages } from "./model/messages";
import { navigate } from "./router";
import { FakeSocket } from "./test-socket";
import { FakeUpload } from "./test-upload";

const chrome = { brands: [{ brand: "Google Chrome", version: "150" }], mobile: false, platform: "Linux" };
const fr = { langs: ["fr-FR"], processLocally: true, quality: "dictation" };

class Speech {
  static available = vi.fn(async () => "available");
  static install = vi.fn(async () => true);
  static started: Speech[] = [];
  private local = false;
  private level = "command";
  get processLocally() { return this.local; }
  set processLocally(value: boolean) { this.local = value; }
  get quality() { return this.level; }
  set quality(value: string) { this.level = value; }
  lang = "";
  continuous = true;
  interimResults = true;
  onstart?: () => void;
  onaudioend?: () => void;
  onresult?: (event: { results: { isFinal: boolean; 0: { transcript: string } }[] }) => void;
  onerror?: (event: { error: string; message: string }) => void;
  onend?: () => void;
  start() { Speech.started.push(this); }
  stop() {}
  abort() {}
  result(transcript: string, isFinal = true) {
    this.onresult?.({ results: [{ isFinal, 0: { transcript } }] });
  }
  finish(text: string) {
    this.result(text);
    this.onend?.();
  }
}

async function chat(simple = false) {
  history.pushState(null, "", "/");
  const view = render(<App />);
  const socket = FakeSocket.last();
  await act(async () => {
    socket.open();
    socket.receive({ type: "hello", thread: 1, log_id: "main", last_seq: 0, simple });
    await new Promise((resolve) => setTimeout(resolve, 25));
  });
  return { socket, view };
}

const input = () => screen.getByRole("textbox", { name: "Message" }) as HTMLTextAreaElement;
const button = (name: string) => screen.getByRole("button", { name });
const begin = () => {
  fireEvent.click(button("Dicter en français sur cet appareil"));
  return Speech.started.at(-1)!;
};

describe("dictating an editable draft", () => {
  beforeEach(() => {
    FakeSocket.install();
    FakeUpload.install();
    Speech.available.mockReset();
    Speech.install.mockReset();
    Speech.started = [];
    vi.stubGlobal("isSecureContext", true);
    vi.stubGlobal("SpeechRecognition", Speech);
    vi.stubGlobal("webkitSpeechRecognition", Speech);
    Object.defineProperty(navigator, "userAgentData", { configurable: true, value: chrome });
    Object.defineProperty(navigator, "userActivation", { configurable: true, value: { isActive: true } });
  });
  afterEach(() => {
    Reflect.deleteProperty(navigator, "userAgentData");
    Reflect.deleteProperty(navigator, "userActivation");
    localStorage.removeItem("fronde.ui.language");
    vi.useRealTimers();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });

  it.each(["insecure", "mobile", "webview", "legacy", "unknown", "no-local", "no-quality", "no-install"])(
    "keeps the plain editor without even querying an unsuitable engine (%s)", async (kind) => {
      if (kind === "insecure") vi.stubGlobal("isSecureContext", false);
      if (kind === "mobile") Object.defineProperty(navigator, "userAgentData", { value: { ...chrome, mobile: true } });
      if (kind === "webview") Object.defineProperty(navigator, "userAgentData", { value: { ...chrome, platform: "Android" } });
      if (kind === "legacy") vi.stubGlobal("SpeechRecognition", undefined);
      if (kind === "unknown") Object.defineProperty(navigator, "userAgentData", { value: undefined });
      if (kind.startsWith("no-")) {
        class Partial extends Speech {}
        Object.defineProperties(Partial.prototype, Object.getOwnPropertyDescriptors(Speech.prototype));
        if (kind === "no-install") Object.defineProperty(Partial, "install", { value: undefined });
        else Object.defineProperty(Partial.prototype, kind === "no-local" ? "processLocally" : "quality", { value: false });
        vi.stubGlobal("SpeechRecognition", Partial);
      }
      const { socket } = await chat();
      expect(screen.queryByRole("button", { name: /dict/i })).toBeNull();
      expect(Speech.available).not.toHaveBeenCalled();
      expect(Speech.install).not.toHaveBeenCalled();
      await userEvent.type(input(), "Salut{Enter}");
      expect(socket.sent.at(-1)).toMatchObject({ type: "send", text: "Salut" });
    },
  );

  it.each(["unavailable", "unknown", "reject"])("does not offer remote recognition for %s", async (status) => {
    if (status === "reject") Speech.available.mockRejectedValueOnce(new Error("private diagnostic"));
    else Speech.available.mockResolvedValueOnce(status);
    await chat();
    expect(Speech.available).toHaveBeenCalledWith(fr);
    expect(screen.queryByRole("button", { name: /dict/i })).toBeNull();
    expect(screen.queryByText(/private diagnostic/)).toBeNull();
    expect(Speech.install).not.toHaveBeenCalled();
    expect(Speech.started).toHaveLength(0);
  });

  it("uses a separate language consent and checks availability again before enabling a start", async () => {
    const en = { ...fr, langs: ["en-US"] };
    localStorage.setItem("fronde.ui.language", "en");
    Speech.available.mockResolvedValueOnce("downloadable");
    const { socket } = await chat(true);
    expect(Speech.available).toHaveBeenCalledExactlyOnceWith(en);
    await userEvent.click(button("Set up on-device dictation"));
    expect(screen.getByText(/browser may download/i)).toBeTruthy();
    expect(Speech.install).not.toHaveBeenCalled();
    await userEvent.click(button("Enable English"));
    expect(Speech.install).toHaveBeenCalledExactlyOnceWith(en);
    expect(Speech.available).toHaveBeenNthCalledWith(2, en);
    expect(screen.getByText(/English is ready/)).toBeTruthy();
    expect(Speech.started).toHaveLength(0);
    await userEvent.click(button("Dictate in English on this device"));
    expect(Speech.started[0]?.lang).toBe("en-US");
    act(() => Speech.started[0]?.finish("Hello"));
    expect(input().value).toBe("Hello");
    expect(socket.sent).toHaveLength(1);
  });

  it("does not rely on a successful installation if the language is still unavailable", async () => {
    Speech.available.mockResolvedValueOnce("downloading").mockResolvedValueOnce("unavailable");
    await chat();
    await userEvent.click(button("Configurer la dictée sur cet appareil"));
    await userEvent.click(button("Activer le français"));
    expect(screen.getByRole("alert").textContent).toMatch(/indisponible/);
    expect(screen.queryByRole("button", { name: /Dicter en/ })).toBeNull();
    expect(Speech.started).toHaveLength(0);
  });

  it.each(["install", "start"])("requires an active gesture to %s", async (action) => {
    if (action === "install") Speech.available.mockResolvedValueOnce("downloadable");
    await chat();
    Object.defineProperty(navigator, "userActivation", { value: { isActive: false } });
    if (action === "install") {
      fireEvent.click(button("Configurer la dictée sur cet appareil"));
      fireEvent.click(button("Activer le français"));
    } else begin();
    expect(Speech.install).not.toHaveBeenCalled();
    expect(Speech.started).toHaveLength(0);
  });

  it("does not re-enable a language from a cancelled setup", async () => {
    let finish!: (ok: boolean) => void;
    Speech.available.mockResolvedValueOnce("downloadable");
    Speech.install.mockReturnValueOnce(new Promise((resolve) => { finish = resolve; }));
    await chat();
    fireEvent.click(button("Configurer la dictée sur cet appareil"));
    fireEvent.click(button("Activer le français"));
    fireEvent.click(button("Fermer le message de dictée"));
    await act(async () => finish(true));
    expect(Speech.available).toHaveBeenCalledTimes(1);
    expect(Speech.started).toHaveLength(0);
    expect(screen.queryByRole("button", { name: /Dicter en/ })).toBeNull();
  });

  it("keeps a requested language setup and external focus when no phrase has started", async () => {
    let finish!: (ok: boolean) => void;
    Speech.available.mockResolvedValueOnce("downloadable");
    Speech.install.mockReturnValueOnce(new Promise((resolve) => { finish = resolve; }));
    await chat();
    await userEvent.click(button(messages.fr.dictation.setup));
    await userEvent.click(button(messages.fr.dictation.enable));
    const elsewhere = button(messages.fr.files);
    act(() => elsewhere.focus());
    await act(async () => finish(true));
    expect(screen.getByText(messages.fr.dictation.enabled)).toBeTruthy();
    expect(document.activeElement).toBe(elsewhere);
    expect(Speech.started).toHaveLength(0);
  });

  it("keeps a successful availability probe when the page briefly hides before its reply", async () => {
    let finish!: (status: string) => void;
    Speech.available.mockReturnValueOnce(new Promise((resolve) => { finish = resolve; }));
    await chat();
    const visible = vi.spyOn(document, "visibilityState", "get").mockReturnValue("hidden");
    await act(async () => {
      document.dispatchEvent(new Event("visibilitychange"));
      visible.mockReturnValue("visible");
      document.dispatchEvent(new Event("visibilitychange"));
      finish("available");
    });
    expect(button("Dicter en français sur cet appareil")).toBeTruthy();
    expect(Speech.started).toHaveLength(0);
  });

  it.each(["fr", "en"] as const)("gates dictation on the visible panel, not the last tab (%s)", async (lang) => {
    localStorage.setItem("fronde.ui.language", lang);
    const t = messages[lang];
    const load = vi.fn(async () => Response.json({ root: "/agent", entries: [], truncated: false }));
    vi.stubGlobal("fetch", load);
    const { socket } = await chat();
    const mic = { name: t.dictation.ready };
    fireEvent.change(input(), { target: { value: "A" } });
    await userEvent.click(button(mic.name));
    const previous = Speech.started[0]!;
    const abort = vi.spyOn(previous, "abort");
    act(() => previous.onstart?.());
    await userEvent.click(button(t.files));
    expect(screen.getByRole("dialog")).toBeTruthy();
    expect(abort).toHaveBeenCalledOnce();
    expect(screen.queryByRole("button", mic)).toBeNull();

    await userEvent.click(screen.getByRole("link", { name: t.newChat }));
    expect(location.pathname).toBe("/new");
    expect(screen.queryByRole("dialog")).toBeNull();
    await userEvent.click(await screen.findByRole("button", mic));
    act(() => previous.finish("late"));
    expect(input().value).toBe("");
    act(() => Speech.started[1]!.finish("B"));
    expect(input().value).toBe("B");
    expect(socket.sent).toHaveLength(1);
    expect(load).toHaveBeenCalledTimes(1);

    act(() => navigate({ view: "thread", id: 1 }));
    expect(screen.getByRole("dialog")).toBeTruthy();
    expect(input().value).toBe("A");
    expect(screen.queryByRole("button", mic)).toBeNull();
  });

  it("does not reuse a session across a fast reconnect", async () => {
    const { socket } = await chat();
    const old = begin();
    await act(async () => {
      socket.drop(1006);
      document.dispatchEvent(new Event("visibilitychange"));
      const next = FakeSocket.last();
      expect(next).not.toBe(socket);
      next.open();
      next.receive({ type: "hello", thread: 1, log_id: "main", last_seq: 0, simple: false });
      await new Promise((resolve) => setTimeout(resolve, 25));
    });
    const fresh = begin();
    act(() => {
      old.finish("old");
      fresh.finish("fresh");
    });
    expect(input().value).toBe("fresh");
    expect(Speech.started).toHaveLength(2);
  });

  it("handles a synchronous permission error without using a second engine", async () => {
    const start = vi.spyOn(Speech.prototype, "start").mockImplementation(() => {
      throw new DOMException("private diagnostic", "NotAllowedError");
    });
    await chat();
    button(messages.fr.dictation.ready).focus();
    begin();
    expect(start).toHaveBeenCalledOnce();
    expect(screen.getByRole("alert").textContent).toMatch(/micro refusé/);
    expect(screen.queryByText(/private diagnostic/)).toBeNull();
    expect(input().value).toBe("");
    expect(document.activeElement).toBe(input());
  });

  it("accepts no provisional text on a natural end", async () => {
    await chat();
    const speech = begin();
    act(() => {
      speech.onstart?.();
      speech.result("not final", false);
      speech.onaudioend?.();
      speech.onend?.();
    });
    expect(screen.getByRole("alert").textContent).toMatch(/Aucune parole/);
    expect(input().value).toBe("");
  });

  it("checks local settings on the actual recognizer before starting", async () => {
    vi.spyOn(Speech.prototype, "processLocally", "set").mockImplementation(() => {});
    await chat();
    begin();
    expect(Speech.started).toHaveLength(0);
    expect(screen.getByRole("alert").textContent).toMatch(/indisponible/);
  });

  it("only inserts final text at the caret, keeps files and waits for an explicit send", async () => {
    const { socket } = await chat();
    expect(Speech.available).toHaveBeenCalledExactlyOnceWith(fr);
    expect(Speech.install).not.toHaveBeenCalled();
    expect(Speech.started).toHaveLength(0);
    await userEvent.type(input(), "Bonjour !");
    fireEvent.paste(input(), { clipboardData: { files: [new File(["x"], "a.txt")], getData: () => "" } });
    act(() => FakeUpload.all[0]!.keep("a1"));
    input().setSelectionRange(8, 8);
    const speech = begin();
    const stop = vi.spyOn(speech, "stop");
    expect(speech).toMatchObject({
      processLocally: true, quality: "dictation", lang: "fr-FR", continuous: false, interimResults: false,
    });
    expect(screen.getByText(/Accès au micro/)).toBeTruthy();
    act(() => speech.onstart?.());
    expect(screen.getByText(/À l’écoute/)).toBeTruthy();
    act(() => speech.result("non", false));
    expect(input().value).toBe("Bonjour !");
    await userEvent.click(button("Arrêter la dictée"));
    expect(stop).toHaveBeenCalledOnce();
    expect(screen.getByText(/Transcription/)).toBeTruthy();
    act(() => speech.finish(" les amis "));
    expect(input().value).toBe("Bonjour les amis !");
    expect(input().selectionStart).toBe(16);
    expect(socket.sent).toHaveLength(1);
    expect(FakeUpload.all).toHaveLength(1);
    fireEvent.change(input(), { target: { value: "Bonjour les amis." } });
    fireEvent.keyDown(input(), { key: "Enter", isComposing: true });
    fireEvent.keyDown(input(), { key: "Enter", repeat: true });
    expect(socket.sent).toHaveLength(1);
    fireEvent.keyDown(input(), { key: "Enter" });
    expect(socket.sent.at(-1)).toEqual({ type: "send", thread: 1, text: "Bonjour les amis.", attachments: ["a1"] });
  });

  it("keeps all selected text and the final words in the original conversation only", async () => {
    const { socket } = await chat();
    fireEvent.change(input(), { target: { value: "Bonjour Marie" } });
    input().setSelectionRange(0, 7);
    const speech = begin();
    act(() => speech.finish("chère"));
    expect(input().value).toBe("Bonjour chère Marie");
    act(() => navigate({ view: "new" }));
    expect(input().value).toBe("");
    act(() => navigate({ view: "thread", id: 1 }));
    expect(input().value).toBe("Bonjour chère Marie");
    expect(socket.sent).toHaveLength(1);
  });

  it("can replace a dictated draft with exactly its previous text before sending", async () => {
    const { socket } = await chat();
    const keys = userEvent.setup();
    const editor = input();
    await keys.type(editor, "Bonjour monde");
    editor.setSelectionRange(7, 7);
    const speech = begin();
    act(() => speech.finish("encore"));
    expect(editor.value).toBe("Bonjour encore monde");
    editor.select();
    await keys.paste("Bonjour monde");
    await keys.keyboard("{Enter}");
    expect(socket.sent.at(-1)).toMatchObject({ type: "send", text: "Bonjour monde" });
  });

  it.each([false, true])("respects the active end of a selection (reversed: %s)", async (reversed) => {
    const { socket } = await chat();
    const editor = input();
    fireEvent.change(editor, { target: { value: "Bonjour monde" } });
    editor.setSelectionRange(4, 7, "backward");
    const pending = begin();
    editor.focus();
    if (reversed) editor.setSelectionRange(4, 7, "forward");
    act(() => pending.finish("encore"));
    expect(editor.value).toBe(reversed ? "Bonjour monde" : "Bonjour encore monde");
    if (reversed) {
      expect([editor.selectionStart, editor.selectionEnd, editor.selectionDirection]).toEqual([4, 7, "forward"]);
    }
    expect(socket.sent.map((item) => item.type)).toEqual(["hello"]);
  });

  it.each([
    { change: "moves the caret", start: 13, end: 13, fresh: "Bonjour monde encore" },
    { change: "selects text ending at the old caret", start: 0, end: 7, fresh: "Bonjour encore monde" },
    { change: "selects text starting at the old caret", start: 7, end: 13, fresh: "Bonjour monde encore", stop: true },
  ])("preserves the draft when the user $change before the transcript arrives", async ({ start, end, fresh, stop }) => {
    const { socket } = await chat();
    const editor = input();
    fireEvent.change(editor, { target: { value: "Bonjour monde" } });
    editor.setSelectionRange(7, 7);
    const pending = begin();
    act(() => pending.onstart?.());
    if (!stop) act(() => pending.onaudioend?.());
    editor.focus();
    editor.setSelectionRange(start, end);
    if (stop) await userEvent.click(button(messages.fr.dictation.stop));
    act(() => pending.finish("ancienne phrase"));
    expect(editor.value).toBe("Bonjour monde");
    expect([editor.selectionStart, editor.selectionEnd]).toEqual([start, end]);
    expect(document.activeElement).toBe(editor);

    const next = begin();
    act(() => next.finish("encore"));
    expect(editor.value).toBe(fresh);
    expect(socket.sent.map((item) => item.type)).toEqual(["hello"]);
  });

  it("explains a denied mic without leaking the engine's diagnostic or sending anything", async () => {
    const { socket } = await chat(true);
    await userEvent.type(input(), "Avant");
    const speech = begin();
    act(() => {
      speech.onerror?.({ error: "not-allowed", message: "private diagnostic" });
      speech.finish("late");
    });
    expect(screen.getByRole("alert").textContent).toMatch(/micro refusé/);
    expect(screen.queryByText(/private diagnostic/)).toBeNull();
    expect(input().value).toBe("Avant");
    expect(document.activeElement).toBe(input());
    await userEvent.click(button(messages.fr.dictation.dismiss));
    expect(document.activeElement).toBe(input());
    expect(socket.sent).toHaveLength(1);
  });

  it.each(["opening", "listening", "finishing"])("discards with Escape during %s", async (phase) => {
    const { socket } = await chat();
    const editor = input();
    fireEvent.change(editor, { target: { value: "Avant" } });
    const speech = begin();
    const abort = vi.spyOn(speech, "abort");
    if (phase !== "opening") act(() => speech.onstart?.());
    if (phase === "listening") button(messages.fr.dictation.stop).focus();
    if (phase === "finishing") {
      act(() => speech.onaudioend?.());
      editor.focus();
    }
    const target = document.activeElement!;
    expect(fireEvent.keyDown(target, { key: "Escape", isComposing: true })).toBe(true);
    expect(abort).not.toHaveBeenCalled();
    act(() => {
      speech.result("discard");
      expect(fireEvent.keyDown(target, { key: "Escape" })).toBe(false);
      speech.finish("late");
    });
    expect(abort).toHaveBeenCalledOnce();
    expect(document.activeElement).toBe(editor);
    expect(editor.value).toBe("Avant");
    expect(socket.sent).toHaveLength(1);
  });

  it.each(["stop", "pause"])("returns from %s to the draft, without sending on held Enter", async (end) => {
    const { socket } = await chat();
    const editor = input();
    const { ready, cancel, stop } = messages.fr.dictation;
    const keys = userEvent.setup();
    button(ready).focus();
    await keys.keyboard("{Enter}");
    const speech = Speech.started[0]!;
    act(() => speech.onstart?.());
    expect(document.activeElement).toBe(button(cancel));
    await keys.tab({ shift: true });
    await keys.tab({ shift: true });
    expect(document.activeElement).toBe(button(stop));
    if (end === "stop") await keys.keyboard("{Enter}");
    else act(() => speech.onaudioend?.());
    expect(document.activeElement).toBe(button(cancel));
    act(() => speech.finish("Bonjour"));
    expect(document.activeElement).toBe(editor);
    expect(editor.selectionStart).toBe(7);
    expect(fireEvent.keyDown(editor, { key: "Enter", repeat: true })).toBe(false);
    expect(fireEvent.keyDown(editor, { key: "Enter", shiftKey: true, repeat: true })).toBe(true);
    expect(fireEvent.keyDown(editor, { key: "Enter", isComposing: true })).toBe(true);
    expect(socket.sent).toHaveLength(1);
    await keys.keyboard("{Enter}");
    expect(socket.sent.at(-1)).toMatchObject({ type: "send", text: "Bonjour" });
  });

  it("blocks repeated activations, not Tab, on speech controls and Send", async () => {
    const { socket } = await chat();
    await userEvent.type(input(), "Avant");
    const { ready, cancel, stop } = messages.fr.dictation;
    const repeat = (name: string) => {
      expect(fireEvent.keyDown(button(name), { key: "Enter", repeat: true })).toBe(false);
      expect(fireEvent.keyDown(button(name), { key: "Tab", repeat: true })).toBe(true);
    };
    repeat(messages.fr.send);
    repeat(ready);
    const speech = begin();
    act(() => speech.onstart?.());
    repeat(cancel);
    repeat(stop);
    await userEvent.click(button(cancel));
    expect(document.activeElement).toBe(input());
    expect(socket.sent).toHaveLength(1);
  });

  it.each(["Enter", "Space"])("blocks a held Shift+Enter on Send, then accepts a fresh %s", async (key) => {
    const { socket } = await chat();
    await userEvent.type(input(), "Avant");
    begin();
    const send = button(messages.fr.send);
    send.focus();
    expect(fireEvent.keyDown(send, { key: "Enter", shiftKey: true, repeat: true })).toBe(false);
    expect(socket.sent).toHaveLength(1);
    await userEvent.keyboard(key === "Enter" ? "{Enter}" : " ");
    expect(socket.sent.at(-1)).toMatchObject({ type: "send", text: "Avant" });
  });

  it.each(["elsewhere", "hidden"])("does not claim focus or insert words when the editor is %s", async (where) => {
    await chat();
    const editor = input();
    const speech = begin();
    act(() => speech.onstart?.());
    const other = button(messages.fr.attachFiles);
    if (where === "elsewhere") {
      other.focus();
      expect(fireEvent.keyDown(other, { key: "Escape" })).toBe(true);
    } else editor.hidden = true;
    act(() => speech.finish("ignored"));
    expect(editor.value).toBe("");
    expect(document.activeElement).not.toBe(editor);
    if (where === "elsewhere") expect(document.activeElement).toBe(other);
  });

  it.each(["opening", "listening", "finishing"])("discards the %s phrase after leaving and returning to the composer", async (phase) => {
    const { socket } = await chat();
    const editor = input();
    await userEvent.type(editor, "Bonjour Marie");
    editor.setSelectionRange(4, 7, "backward");
    const previous = begin();
    const abort = vi.spyOn(previous, "abort");
    if (phase !== "opening") act(() => previous.onstart?.());
    if (phase === "finishing") await userEvent.click(button(messages.fr.dictation.stop));
    const elsewhere = button(messages.fr.files);
    act(() => {
      previous.result("ancienne phrase");
      if (phase === "finishing") (document.activeElement as HTMLElement).blur();
      elsewhere.focus();
      expect(document.activeElement).toBe(elsewhere);
      editor.focus();
      previous.finish("ancienne phrase");
    });
    expect(editor.value).toBe("Bonjour Marie");
    expect([editor.selectionStart, editor.selectionEnd, editor.selectionDirection]).toEqual([4, 7, "backward"]);
    expect(abort).toHaveBeenCalledOnce();
    expect(document.activeElement).toBe(editor);
    const fresh = begin();
    act(() => {
      previous.finish("encore en retard");
      fresh.finish("chère");
    });
    expect(editor.value).toBe("Bonjour chère Marie");
    expect(socket.sent.map((frame) => frame.type)).toEqual(["hello"]);
  });

  it("does not mistake a blur without a page target for leaving the composer", async () => {
    const { socket } = await chat();
    const speech = begin();
    const cancel = button(messages.fr.dictation.cancel);
    expect(document.activeElement).toBe(cancel);
    act(() => {
      cancel.blur();
      expect(document.activeElement).toBe(document.body);
      input().focus();
      speech.finish("Bonjour");
    });
    expect(input().value).toBe("Bonjour");
    expect(socket.sent.map((frame) => frame.type)).toEqual(["hello"]);
  });

  it.each(["cancel", "hide", "pagehide", "disconnect", "edit", "compose", "send", "unmount", "thread"])(
    "aborts and rejects a late result on %s, even in the same task", async (reason) => {
      const { socket, view } = await chat();
      fireEvent.change(input(), { target: { value: "A" } });
      const speech = begin();
      const abort = vi.spyOn(speech, "abort");
      act(() => {
        speech.onstart?.();
        speech.result("partial");
        if (reason === "cancel") fireEvent.click(button("Annuler la dictée"));
        if (reason === "hide") {
          vi.spyOn(document, "visibilityState", "get").mockReturnValue("hidden");
          document.dispatchEvent(new Event("visibilitychange"));
        }
        if (reason === "pagehide") dispatchEvent(new Event("pagehide"));
        if (reason === "disconnect") socket.drop(1006);
        if (reason === "edit") fireEvent.change(input(), { target: { value: "B" } });
        if (reason === "compose") fireEvent.compositionStart(input());
        if (reason === "send") fireEvent.click(button("Envoyer"));
        if (reason === "unmount") view.unmount();
        if (reason === "thread") navigate({ view: "new" });
        speech.finish("late");
      });
      expect(abort).toHaveBeenCalled();
      if (reason === "thread") {
        expect(input().value).toBe("");
        act(() => navigate({ view: "thread", id: 1 }));
      }
      if (reason !== "unmount") expect(input().value).toBe(reason === "edit" ? "B" : "A");
      if (reason === "send") expect(screen.getByText(/Envoi non confirmé/)).toBeTruthy();
      expect(socket.sent.filter((item) => item.type === "send")).toEqual(
        reason === "send" ? [{ type: "send", thread: 1, text: "A" }] : [],
      );
    },
  );

  it("does not turn a pending Cancel click into Stop when permission arrives", async () => {
    await chat();
    const speech = begin();
    const stop = vi.spyOn(speech, "stop");
    const abort = vi.spyOn(speech, "abort");
    const pending = button("Annuler la dictée");
    act(() => speech.onstart?.());
    fireEvent.click(pending);
    act(() => speech.finish("discarded"));
    expect(stop).not.toHaveBeenCalled();
    expect(abort).toHaveBeenCalledOnce();
    expect(input().value).toBe("");
  });

  it("does not turn a pending Cancel click into a fresh microphone request at natural end", async () => {
    await chat();
    const speech = begin();
    act(() => speech.onstart?.());
    const pending = button("Annuler la dictée");
    act(() => speech.finish("finished"));
    fireEvent.click(pending);
    expect(Speech.started).toHaveLength(1);
    expect(input().value).toBe("finished");
  });

  it("also aborts a late start after cancellation and ignores it during a fresh attempt", async () => {
    await chat();
    const before = begin();
    const abort = vi.spyOn(before, "abort");
    fireEvent.click(button("Annuler la dictée"));
    expect(abort).toHaveBeenCalledOnce();
    const next = begin();
    act(() => {
      before.onstart?.();
      before.finish("stale");
      next.finish("current");
    });
    expect(abort).toHaveBeenCalledTimes(2);
    expect(input().value).toBe("current");
  });

  it("bounds a stalled engine, discarding provisional text", async () => {
    await chat();
    vi.useFakeTimers();
    const speech = begin();
    const abort = vi.spyOn(speech, "abort");
    act(() => {
      speech.onstart?.();
      speech.result("interim", false);
      vi.advanceTimersByTime(60_000);
      speech.onend?.();
    });
    expect(abort).toHaveBeenCalledOnce();
    expect(input().value).toBe("");
    expect(screen.getByRole("alert").textContent).toMatch(/délai/i);
  });
});
