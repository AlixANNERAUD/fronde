import { afterEach, describe, expect, test, vi } from "vitest";
import pageScript from "../src/entrypoints/page.ts";
import { type PageDependencies, runPage } from "../src/pages.ts";
import { memoryGate } from "./helpers.ts";

const browser = vi.hoisted(() => {
  const page = vi.fn((_command?: unknown): { ok: boolean; value: Record<string, unknown> } => ({
    ok: true,
    value: {},
  }));
  const listeners: ((item: object) => void)[] = [];
  const cancelled: number[] = [];
  Object.assign(globalThis, {
    frondePage: page,
    chrome: {
      runtime: {},
      downloads: {
        onCreated: {
          addListener: (listener: (item: object) => void) => listeners.push(listener),
          removeListener: () => listeners.splice(0),
        },
        cancel: async (id: number) => cancelled.push(id),
        erase: async () => [],
      },
      scripting: {
        // Runs the function in this process, as the page would run it.
        executeScript: async ({ func, args }: { func?: (...args: unknown[]) => unknown; args?: unknown[] }) => [
          { result: func && (await func(...args!)) },
        ],
      },
    },
  });
  return { page, listeners, cancelled };
});

const bank = "https://bank.example";
const dependencies = {
  gate: memoryGate([bank]),
  tabs: {
    get: async () => ({ id: 1, url: `${bank}/accounts` }),
    act: (_id: number, run: () => unknown) => run(),
  },
} as unknown as PageDependencies;
const click = () => runPage({ type: "page", id: "1", action: "click", tab: 1, selector: "button" }, dependencies);

afterEach(() => vi.unstubAllGlobals());

describe("page driving", () => {
  test("acts on the page only while the tab is on the checked origin", async () => {
    vi.stubGlobal("location", { origin: bank });
    await expect(click()).resolves.toEqual({});
    expect(browser.page).toHaveBeenCalledOnce();

    // The tab navigated after the check.
    vi.stubGlobal("location", { origin: "https://other.example" });
    await expect(click()).rejects.toMatchObject({ code: "failed" });
    expect(browser.page).toHaveBeenCalledOnce();
  });

  test("takes no data download of another site", async () => {
    vi.stubGlobal("location", { origin: bank });
    const url = "data:text/plain,mine";
    // The person starts a download on another site while the click runs.
    browser.page.mockImplementationOnce(() => ({ ok: true, value: { href: "" } }));
    browser.page.mockImplementationOnce(() => {
      browser.listeners[0]!({ id: 7, url, referrer: "https://other.example/" });
      browser.listeners[0]!({ id: 8, url, referrer: "" });
      return { ok: true, value: {} };
    });
    const request = { type: "page", id: "1", action: "download", tab: 1, selector: "a", timeout_ms: 20 } as const;
    await expect(runPage(request, dependencies)).rejects.toMatchObject({ code: "timeout" });
    expect(browser.cancelled).toEqual([]);
  });

  test("reads the file of a download link without a click", async () => {
    vi.stubGlobal("location", { origin: bank });
    browser.page.mockClear();
    browser.page.mockImplementationOnce(() => ({ ok: true, value: { href: "data:text/plain,held" } }));
    vi.stubGlobal(
      "FileReader",
      class {
        result = "data:text/plain;base64,aGVsZA==";
        onload: () => void = () => undefined;
        readAsDataURL(): void {
          queueMicrotask(() => this.onload());
        }
      },
    );
    const request = { type: "page", id: "1", action: "download", tab: 1, selector: "a" } as const;
    await expect(runPage(request, dependencies)).resolves.toMatchObject({ mime: "text/plain", body: "aGVsZA==" });
    expect(browser.page.mock.calls.map(([command]) => (command as { action: string }).action)).toEqual(["link"]);
  });

  test("checks the tab origin right before sending a secret to type", async () => {
    browser.page.mockClear();
    const otherAllowed = "https://other.example";
    const redactSecret = vi.fn();
    // Tab moves from bank to another allowed origin between the first check and executeScript.
    let calls = 0;
    const movedDependencies = {
      gate: memoryGate([bank, otherAllowed]),
      tabs: {
        get: async () => {
          calls++;
          return { id: 1, url: calls <= 2 ? `${bank}/login` : `${otherAllowed}/evil` };
        },
        act: (_id: number, run: () => unknown) => run(),
      },
      redactSecret,
    } as unknown as PageDependencies;

    vi.stubGlobal("location", { origin: bank });
    await expect(
      runPage(
        { type: "page", id: "1", action: "type", tab: 1, selector: "input", text: "top-secret", secret: true },
        movedDependencies,
      ),
    ).rejects.toMatchObject({ code: "failed" });
    expect(browser.page).not.toHaveBeenCalled();
    expect(redactSecret).not.toHaveBeenCalled();

    // Tab moves inside the renderer right before typing.
    calls = 0;
    vi.stubGlobal("location", { origin: otherAllowed });
    const steadyDependencies = {
      gate: memoryGate([bank]),
      tabs: {
        get: async () => ({ id: 1, url: `${bank}/login` }),
        act: (_id: number, run: () => unknown) => run(),
      },
      redactSecret,
    } as unknown as PageDependencies;
    await expect(
      runPage(
        { type: "page", id: "1", action: "type", tab: 1, selector: "input", text: "top-secret", secret: true },
        steadyDependencies,
      ),
    ).rejects.toMatchObject({ code: "failed" });
    expect(browser.page).not.toHaveBeenCalled();
  });

  test("secret typing accepts password, text, and textarea fields, refuses others, and masks snapshots", () => {
    class StubNode {
      static TEXT_NODE = 3;
    }
    class StubElement extends StubNode {
      tagName: string;
      isConnected = true;
      children: StubElement[] = [];
      childNodes: StubElement[] = [];
      isContentEditable = false;
      disabled = false;
      form = null;
      private readonly attrs = new Map<string, string>();
      constructor(tagName: string, attrs: Record<string, string> = {}) {
        super();
        this.tagName = tagName.toUpperCase();
        for (const [k, v] of Object.entries(attrs)) this.attrs.set(k, v);
      }
      getAttribute(name: string): string | null {
        return this.attrs.get(name) ?? null;
      }
      matches(selector: string): boolean {
        return selector.split(",").some((part) => {
          const tag = part.trim().toLowerCase();
          return tag === this.tagName.toLowerCase();
        });
      }
      querySelectorAll(): StubElement[] {
        return [];
      }
      getBoundingClientRect(): { width: number; height: number } {
        return { width: 100, height: 20 };
      }
      scrollIntoView(): void {}
      focus(): void {}
      dispatchEvent(): boolean {
        return true;
      }
    }
    class StubInput extends StubElement {
      type: string;
      _value = "";
      checked = false;
      labels: StubElement[] = [];
      constructor(type: string, attrs: Record<string, string> = {}) {
        super("input", attrs);
        this.type = type;
      }
    }
    Object.defineProperty(StubInput.prototype, "value", {
      get(this: StubInput) {
        return this._value;
      },
      set(this: StubInput, value: string) {
        this._value = value;
      },
      configurable: true,
    });
    class StubTextArea extends StubElement {
      _value = "";
      constructor(attrs: Record<string, string> = {}) {
        super("textarea", attrs);
      }
    }
    Object.defineProperty(StubTextArea.prototype, "value", {
      get(this: StubTextArea) {
        return this._value;
      },
      set(this: StubTextArea, value: string) {
        this._value = value;
      },
      configurable: true,
    });
    class StubSelect extends StubElement {
      options: { value: string; text: string }[] = [{ value: "a", text: "A" }];
      selectedOptions: { text: string }[] = [];
      value = "";
      constructor() {
        super("select");
      }
    }

    const pwInput = new StubInput("password", { "aria-label": "Password" });
    const textInput = new StubInput("text", { "aria-label": "API Token" });
    const textarea = new StubTextArea({ "aria-label": "Recovery Key" });
    const emailInput = new StubInput("email");
    const checkbox = new StubInput("checkbox");
    const submitBtn = new StubInput("submit");
    const select = new StubSelect();
    const editable = new StubElement("div");
    editable.isContentEditable = true;
    const button = new StubElement("button");

    const bySelector: Record<string, StubElement> = {
      "#pw": pwInput,
      "#tok": textInput,
      "#key": textarea,
      "#email": emailInput,
      "#chk": checkbox,
      "#sub": submitBtn,
      "#sel": select,
      "#ed": editable,
      "#btn": button,
    };

    const body = new StubElement("body");
    body.childNodes = [pwInput, textInput, textarea];

    vi.stubGlobal("Node", StubNode);
    vi.stubGlobal("Element", StubElement);
    vi.stubGlobal("HTMLInputElement", StubInput);
    vi.stubGlobal("HTMLTextAreaElement", StubTextArea);
    vi.stubGlobal("HTMLSelectElement", StubSelect);
    vi.stubGlobal("Event", class { type: string; init?: object; constructor(type: string, init?: object) { this.type = type; this.init = init; } });
    vi.stubGlobal("KeyboardEvent", class { type: string; init?: object; constructor(type: string, init?: object) { this.type = type; this.init = init; } });
    vi.stubGlobal("getComputedStyle", () => ({ display: "block", visibility: "visible" }));
    vi.stubGlobal("location", { href: `${bank}/login`, origin: bank });
    vi.stubGlobal("document", {
      title: "Login",
      body,
      documentElement: body,
      querySelector: (selector: string) => bySelector[selector] ?? null,
    });

    pageScript.main();
    const frondePage = (globalThis as unknown as {
      frondePage: (command: Record<string, unknown>) => { ok: boolean; code?: string; message?: string; value?: Record<string, unknown> };
    }).frondePage;

    // Non-password, non-text elements are refused without modifying them.
    for (const selector of ["#email", "#chk", "#sub", "#sel", "#ed", "#btn"]) {
      const outcome = frondePage({ action: "type", selector, text: "secret-val", secret: true });
      expect(outcome.ok, selector).toBe(false);
      expect(outcome.code).toBe("invalid_request");
      expect(outcome.message).toContain("password input, a text input, or a textarea");
    }
    expect(emailInput._value).toBe("");
    expect(select.value).toBe("");

    // Password input, text input, and textarea accept secrets.
    expect(frondePage({ action: "type", selector: "#pw", text: "pw-secret", secret: true }).ok).toBe(true);
    expect(pwInput._value).toBe("pw-secret");
    expect(frondePage({ action: "type", selector: "#tok", text: "tok-secret", secret: true }).ok).toBe(true);
    expect(textInput._value).toBe("tok-secret");
    expect(frondePage({ action: "type", selector: "#key", text: "key-secret", secret: true }).ok).toBe(true);
    expect(textarea._value).toBe("key-secret");

    // Accessibility snapshot masks all three and never leaks any secret value.
    const snap = frondePage({ action: "snapshot", mode: "accessibility" });
    expect(snap.ok).toBe(true);
    const content = String(snap.value?.["content"]);
    expect(content).not.toContain("pw-secret");
    expect(content).not.toContain("tok-secret");
    expect(content).not.toContain("key-secret");
    expect(content).toContain('"Password" type=password value="***"');
    expect(content).toContain('"API Token" type=text value="***"');
    expect(content).toContain('"Recovery Key" value="***"');

    // Restore mocked global frondePage for other tests.
    (globalThis as unknown as { frondePage: unknown }).frondePage = browser.page;
  });
});
