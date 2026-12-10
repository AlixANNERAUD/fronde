// Loads the built extension in headless Chromium, against a local site and a fake node. It uses a
// new profile under dist/, never a profile of this machine's user.
import { existsSync } from "node:fs";
import { cp, mkdir, readFile, rm, writeFile } from "node:fs/promises";
import { createServer, type IncomingMessage, type Server } from "node:http";
import type { AddressInfo } from "node:net";
import { fileURLToPath } from "node:url";
import { type BrowserContext, chromium, type Page } from "playwright-core";
import { afterAll, beforeAll, describe, expect, test, vi } from "vitest";
import { type WebSocket, WebSocketServer } from "ws";

const executable = [process.env["FRONDE_CHROMIUM"], "/usr/bin/chromium", "/usr/bin/chromium-browser"]
  .concat(chromium.executablePath())
  .find((path) => path && existsSync(path));
if (!executable) console.warn("Chromium is missing: the end-to-end test is skipped (set FRONDE_CHROMIUM).");

// A browser on a busy machine is slow: these limits only stop a test that hangs.
const LIMIT = 90_000;
const PATIENT = { timeout: 30_000 };

const dist = fileURLToPath(new URL("../dist", import.meta.url));
const work = `${dist}/end-to-end`;

const APPLICATION = `<!doctype html><title>Test bank</title>
<h1>Accounts</h1>
<p id="name">loading</p>
<label>Search <input id="search"></label>
<label>Pin <input type="password" value="9999"></label>
<button onclick="document.getElementById('name').textContent = 'clicked ' + search.value">Apply</button>
<a href="/export.csv">Export</a>
<a id="inline" download="note.txt" href="data:text/plain,inline">Note</a>
<a id="statement" target="_blank" href="/statement?link">Statement</a>
<button id="popup" onclick="const opened = window.open(); setTimeout(() => opened.location = '/statement?popup', 300)">
  Sign in elsewhere
</button>
<script>
  // Late enough for the recorder to be in place, as for a request that follows a click.
  setTimeout(async () => {
    const me = await fetch("/api/me", { headers: { authorization: "Bearer header-secret" } });
    document.getElementById("name").textContent = (await me.json()).name;
    const old = new XMLHttpRequest();
    old.open("POST", "/api/echo");
    old.setRequestHeader("x-csrf-token", "csrf-secret");
    old.send("password=body-secret");
  }, 2000);
</script>`;

interface Result {
  id: string;
  ok: boolean;
  value?: any;
  error?: { code: string; message: string; origin?: string };
}

class FakeNode {
  readonly server = new WebSocketServer({ port: 0, host: "127.0.0.1", path: "/ws/browser" });
  readonly received: Record<string, unknown>[] = [];
  private socket: WebSocket | undefined;
  private readonly waiting = new Map<string, (result: Result) => void>();
  private next = 0;

  constructor() {
    this.server.on("connection", (socket) => {
      this.socket = socket;
      socket.on("message", (data) => {
        const message = JSON.parse(String(data));
        this.received.push(message);
        if (message.type === "pair") {
          socket.send(JSON.stringify({ type: "paired", device_id: "d1", device_token: "token" }));
        }
        if (message.type === "result") this.waiting.get(message.id)?.(message);
      });
    });
  }

  get url(): string {
    return `http://127.0.0.1:${(this.server.address() as AddressInfo).port}`;
  }

  send(message: Record<string, unknown>): void {
    this.socket!.send(JSON.stringify(message));
  }

  request(message: Record<string, unknown>): Promise<Result> {
    const id = typeof message.id === "string" ? message.id : `r${++this.next}`;
    const result = new Promise<Result>((resolve) => this.waiting.set(id, resolve));
    this.send({ ...message, id });
    return result;
  }

  async value(message: Record<string, unknown>): Promise<any> {
    const result = await this.request(message);
    expect(result.error).toBeUndefined();
    return result.value;
  }
}

async function bodyOf(request: IncomingMessage): Promise<string> {
  let body = "";
  for await (const chunk of request) body += chunk;
  return body;
}

/** `hosts` collects the host name of each request. */
function site(hosts: string[]): Server {
  return createServer(async (request, response) => {
    hosts.push(request.headers.host!.split(":")[0]!);
    const send = (type: string, body: string, headers: Record<string, string> = {}) =>
      response.writeHead(200, { "content-type": type, ...headers }).end(body);
    if (request.url?.split("?")[0] === "/login") {
      return send("text/html", "<title>Sign in</title><p>Signed in</p>", {
        "set-cookie": "session=cookie-secret; HttpOnly; SameSite=Strict; Path=/",
      });
    }
    if (request.url?.split("?")[0] === "/application") return send("text/html", APPLICATION);
    if (request.url?.split("?")[0] === "/statement") return send("text/html", "<title>Statement</title><p>March</p>");
    if (request.url === "/leave") {
      const port = request.headers.host!.split(":")[1];
      return response.writeHead(307, { location: `http://localhost:${port}/api/echo` }).end();
    }
    if (request.url === "/vault") {
      return send(
        "text/html",
        '<title>Vault</title><form action="/vault/open"><input name="user" aria-label="User">' +
          '<input type="password" name="password" aria-label="Password"><button>Open</button></form>',
      );
    }
    // A page that shows what it was given, in its title and its text.
    if (request.url?.startsWith("/vault/open?")) {
      const given = new URL(request.url, "http://site").searchParams.get("password")!;
      const shown = given.replace(/&/g, "&amp;").replace(/</g, "&lt;");
      return send("text/html", `<title>Vault of ${shown}</title><p>No vault opens with ${shown}</p>`);
    }
    if (request.url === "/api/me") return send("application/json", '{"name":"Ann","access_token":"response-secret"}');
    if (request.url === "/export.csv") {
      return send("text/csv", "date,amount\n2026-12-08,12\n", {
        "content-disposition": 'attachment; filename="export.csv"',
      });
    }
    if (request.url?.split("?")[0] === "/api/echo") {
      const { authorization, cookie, origin, referer } = request.headers;
      const body = await bodyOf(request);
      return send("application/json", JSON.stringify({ authorization, cookie, origin, referer, body }));
    }
    response.writeHead(404).end();
  });
}

const decoded = (base64: string): string => Buffer.from(base64, "base64").toString("utf8");

describe.skipIf(!executable)("the extension in Chromium", { timeout: LIMIT }, () => {
  const node = new FakeNode();
  const hosts: string[] = [];
  const server = site(hosts);
  let origin: string;
  let context: BrowserContext;
  let popup: Page;

  const click = (name: string) => popup.getByRole("button", { name, exact: true }).click();
  const pills = (page: Page) => page.locator("[data-fronde=indicator]").count();
  /** The text of the pill and its first button, which only the debugger can reach: the root is closed. */
  async function pill(page: Page) {
    const session = await context.newCDPSession(page);
    const { root } = await session.send("DOM.getDocument", { depth: -1, pierce: true });
    const find = (node: any, wanted: (node: any) => boolean): any =>
      wanted(node)
        ? node
        : [...(node.shadowRoots ?? []), ...(node.children ?? [])].map((child) => find(child, wanted)).find(Boolean);
    const host = find(root, (node) => node.attributes?.includes("data-fronde"));
    const label = find(host, (node) => node.nodeName === "SPAN").children[0].nodeValue as string;
    const { nodeId } = find(host, (node) => node.nodeName === "BUTTON");
    return { session, label, button: nodeId as number };
  }
  const badge = (tabId: number) => popup.evaluate((tabId) => chrome.action.getBadgeText({ tabId }), tabId);
  /** A click as the person makes it. */
  async function press(page: Page) {
    const { session, button } = await pill(page);
    const { model } = await session.send("DOM.getBoxModel", { nodeId: button });
    await page.mouse.click((model.content[0]! + model.content[4]!) / 2, (model.content[1]! + model.content[5]!) / 2);
  }

  beforeAll(async () => {
    expect(existsSync(`${dist}/chromium/manifest.json`), "run `npm run build` first").toBe(true);
    await rm(work, { recursive: true, force: true });
    await cp(`${dist}/chromium`, `${work}/extension`, { recursive: true });
    // Headless Chromium cannot answer a permission prompt: the browser grants everything here, so
    // the test also checks that the extension still waits for the person's approval.
    const manifest = JSON.parse(await readFile(`${work}/extension/manifest.json`, "utf8"));
    manifest.host_permissions = ["<all_urls>"];
    await writeFile(`${work}/extension/manifest.json`, JSON.stringify(manifest));
    await mkdir(`${work}/home`, { recursive: true });

    await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));
    origin = `http://127.0.0.1:${(server.address() as AddressInfo).port}`;

    context = await chromium.launchPersistentContext(`${work}/profile`, {
      executablePath: executable!,
      headless: false,
      env: { ...(process.env as Record<string, string>), HOME: `${work}/home`, XDG_CONFIG_HOME: `${work}/home` },
      args: [
        "--headless=new",
        `--disable-extensions-except=${work}/extension`,
        `--load-extension=${work}/extension`,
      ],
    });
    const worker = context.serviceWorkers()[0] ?? (await context.waitForEvent("serviceworker"));
    popup = await context.newPage();
    await popup.goto(`chrome-extension://${new URL(worker.url()).host}/popup.html`);
  }, LIMIT);

  afterAll(async () => {
    await context?.close();
    server.closeAllConnections();
    server.close();
    node.server.close();
    await rm(work, { recursive: true, force: true });
  }, LIMIT);

  test("opens its first-run page after the installation", async () => {
    await vi.waitFor(() => {
      expect(context.pages().map((page) => page.url())).toContainEqual(expect.stringMatching(/popup\.html#welcome$/));
    }, PATIENT);
  });

  test("pairs with the code", async () => {
    await popup.getByLabel("Adresse de ton nœud").fill(node.url);
    await popup.getByLabel("Code d'appairage").fill("K7QF-2MXD");
    await click("Appairer");
    await popup.getByText(`Connecté à ${node.url}`).waitFor();
    expect(node.received[0]).toMatchObject({ type: "pair", protocol: 3, code: "K7QF-2MXD" });
  });

  test("acts on an origin only after the person allows it", async () => {
    const refused = await node.request({ type: "page", action: "open", url: `${origin}/application` });
    expect(refused.error).toMatchObject({ code: "origin_not_permitted", origin });
    const granted = node.value({ type: "permission", service: "bank", origin });
    await click("Autoriser");
    expect(await granted).toEqual({ granted: true });
  });

  test("signs in with the person's two clicks", async () => {
    const signedIn = node.value({ type: "sign_in", service: "bank", url: `${origin}/login` });
    await click("Ouvrir la page");
    await popup.getByRole("button", { name: "C'est fait" }).waitFor();
    // The Fronde window has the sign-in page now.
    await vi.waitFor(
      () => expect(context.pages().some((page) => page.url() === `${origin}/login`)).toBe(true),
      PATIENT,
    );
    const before = await node.value({ type: "page", action: "tabs" });
    expect(before.tabs.some((tab: { url: string }) => tab.url === `${origin}/login`)).toBe(false);
    await click("C'est fait");
    expect(await signedIn).toMatchObject({ url: `${origin}/login`, tab: expect.any(Number) });
  });

  test.each(["confirm_sign_in", "cancel"])("handles %s from the node during sign-in", async (type) => {
    const url = `${origin}/login?test=${type}`;
    const signIn = { type: "sign_in", id: `sign-in-${type}`, service: "bank", url };
    const signedIn = type === "confirm_sign_in" ? node.value(signIn) : undefined;
    if (!signedIn) node.send(signIn);
    await click("Ouvrir la page");
    const button = popup.getByRole("button", { name: "C'est fait" });
    await button.waitFor();
    await vi.waitFor(() => expect(context.pages().some((page) => page.url() === url)).toBe(true), PATIENT);
    node.send({ type, id: signIn.id });
    await button.waitFor({ state: "hidden" });
    if (signedIn) {
      expect(await signedIn).toMatchObject({ url, tab: expect.any(Number) });
    } else {
      const { tabs } = await node.value({ type: "page", action: "tabs" });
      expect(tabs.some((tab: { url: string }) => tab.url === url)).toBe(false);
      expect(node.received.some((result) => result.id === signIn.id)).toBe(false);
    }
  });

  let tab: number;

  test("drives a page", async () => {
    const opened = await node.value({ type: "page", action: "open", url: `${origin}/application` });
    expect(opened).toMatchObject({ url: `${origin}/application`, title: "Test bank" });
    tab = opened.tab;
    await node.value({ type: "page", action: "wait", tab, text: "Ann" });

    const { content } = await node.value({ type: "page", action: "snapshot", tab, mode: "accessibility" });
    expect(content).toContain('heading(1) "Accounts"');
    expect(content).toMatch(/\[e\d+\] textbox "Search"/);
    expect(content).not.toContain("9999");
    const ref = /\[(e\d+)\] textbox "Search"/.exec(content)![1];
    await node.value({ type: "page", action: "type", tab, ref, text: "rent" });
    await node.value({ type: "page", action: "click", tab, selector: "button" });
    await node.value({ type: "page", action: "wait", tab, text: "clicked rent" });
    const text = await node.value({ type: "page", action: "snapshot", tab, mode: "text" });
    expect(text.content).toContain("clicked rent");

    const missing = await node.request({ type: "page", action: "click", tab, selector: "#absent" });
    expect(missing.error?.code).toBe("no_such_element");
    const foreign = await node.request({ type: "page", action: "snapshot", tab: 999999 });
    expect(foreign.error?.code).toBe("no_such_tab");

    const image = await node.value({ type: "page", action: "screenshot", tab });
    expect(Buffer.from(image.body, "base64").subarray(1, 4).toString()).toBe("PNG");
  });

  test("shows the pill on its own tabs only, and pauses there", async () => {
    const page = context.pages().find((page) => page.url() === `${origin}/application`)!;
    await vi.waitFor(async () => expect((await pill(page)).label).toBe("Fronde observe"), PATIENT);
    // A new tab of the person in the Fronde window, as after Ctrl+T: Chromium gives it the tab in
    // front as its opener.
    await popup.evaluate(
      async ([url, opener]) => {
        const { windowId } = await chrome.tabs.get(opener as number);
        await chrome.tabs.create({ windowId, openerTabId: opener as number, url: url as string });
      },
      [`${origin}/application?mine`, tab] as const,
    );
    const mine = await vi.waitFor(() => {
      const found = context.pages().find((page) => page.url() === `${origin}/application?mine`);
      expect(found).toBeDefined();
      return found!;
    }, PATIENT);
    const signIn = context.pages().find((page) => page.url() === `${origin}/login`)!;
    expect(await pills(signIn)).toBe(1);
    // Time enough for a pill to come, as on the other tabs.
    await mine.waitForTimeout(1000);
    expect(await pills(mine)).toBe(0);
    await mine.close();

    await vi.waitFor(async () => expect(await badge(tab)).toBe("●"), PATIENT);

    // A script cannot make a trusted click.
    const { session, button } = await pill(page);
    const { object } = await session.send("DOM.resolveNode", { nodeId: button });
    await session.send("Runtime.callFunctionOn", { objectId: object.objectId!, functionDeclaration: "function () { this.click(); }" });
    await node.value({ type: "page", action: "snapshot", tab, mode: "text" });

    await press(page);
    await vi.waitFor(async () => expect((await pill(page)).label).toBe("En pause"), PATIENT);
    await vi.waitFor(async () => expect(await badge(tab)).toBe("II"), PATIENT);
    const refused = await node.request({ type: "page", action: "click", tab, selector: "button" });
    expect(refused.error).toMatchObject({ code: "paused" });
    // The page can remove the pill: it comes back.
    await page.evaluate(() => document.querySelector("[data-fronde=indicator]")!.remove());
    await vi.waitFor(async () => expect((await pill(page)).label).toBe("En pause"), PATIENT);

    await press(page);
    await vi.waitFor(async () => expect((await pill(page)).label).toBe("Fronde observe"), PATIENT);
    await node.value({ type: "page", action: "snapshot", tab, mode: "text" });
  });

  const pageAt = (url: string) =>
    vi.waitFor(() => {
      const found = context.pages().find((page) => page.url() === url);
      expect(found).toBeDefined();
      return found!;
    }, PATIENT);
  const owned = async (): Promise<{ tab: number; url: string }[]> =>
    (await node.value({ type: "page", action: "tabs" })).tabs;
  const ownedAt = (url: string) =>
    vi.waitFor(async () => {
      const found = (await owned()).find((tab) => tab.url === url);
      expect(found).toBeDefined();
      return found!.tab;
    }, PATIENT);

  test("owns the tabs that its clicks open, not the person's", async () => {
    const page = context.pages().find((page) => page.url() === `${origin}/application`)!;
    // The click of the test above is past: longer than CLICK_OPENS_MS.
    await page.waitForTimeout(2_500);
    await page.locator("#statement").click({ button: "middle" });
    const middle = await pageAt(`${origin}/statement?link`);
    await middle.waitForTimeout(1000);
    expect((await owned()).some((tab) => tab.url.includes("/statement"))).toBe(false);
    expect(await pills(middle)).toBe(0);
    await middle.close();

    await node.value({ type: "page", action: "click", tab, selector: "#statement" });
    const link = await ownedAt(`${origin}/statement?link`);
    await node.value({ type: "page", action: "close", tab: link });

    // Playwright turns the popup blocker off: with it, the browser can refuse a pop-up that a
    // script opens without a click of the person.
    await node.value({ type: "page", action: "click", tab, selector: "#popup" });
    const popped = await ownedAt(`${origin}/statement?popup`);
    await node.value({ type: "page", action: "close", tab: popped });
  });

  /** A popup that takes `url` as the tab that the person looks at: headless Chromium has no toolbar. */
  async function popupOn(url: string): Promise<Page> {
    const opened = await context.newPage();
    await opened.goto(popup.url());
    await opened.evaluate(async (url) => {
      const tabs = await chrome.tabs.query({});
      const front = tabs.find((tab) => tab.url === url)!;
      chrome.tabs.query = (async () => [front]) as typeof chrome.tabs.query;
    }, url);
    return opened;
  }

  test("takes the tab that the person gives, until they take it back", async () => {
    const url = `${origin}/statement?given`;
    await popup.evaluate((url) => chrome.windows.create({ url }), url);
    const mine = await pageAt(url);
    const remote = await popupOn(url);
    await remote.getByRole("button", { name: "Confier cet onglet à Fronde" }).click();
    const given = await ownedAt(url);
    await vi.waitFor(async () => expect((await pill(mine)).label).toBe("Fronde observe"), PATIENT);
    const closed = await node.request({ type: "page", action: "close", tab: given });
    expect(closed.error).toMatchObject({ code: "invalid_request" });

    await popup.getByRole("listitem").filter({ hasText: "Statement" }).getByRole("button", { name: "Reprendre la main" }).click();
    await vi.waitFor(async () => expect(await pills(mine)).toBe(0), PATIENT);
    const refused = await node.request({ type: "page", action: "snapshot", tab: given, mode: "text" });
    expect(refused.error?.code).toBe("no_such_tab");

    const asked = node.value({ type: "request_tab", from: "Budget", reason: "Read the statement of March" });
    await remote.getByText("« Budget » demande l'onglet que tu regardes : Read the statement of March").waitFor();
    await remote.getByRole("button", { name: "Confier cet onglet", exact: true }).click();
    expect(await asked).toEqual({ tab: given, url, title: "Statement" });

    await remote.close();
    await mine.close();
  });

  test("records the page's requests, without their secrets", async () => {
    const read = async () => (await node.value({ type: "requests", tab })).records as any[];
    let records: any[] = [];
    await vi.waitFor(async () => {
      records = await read();
      expect(records.find((r) => r.url === `${origin}/api/echo`)?.response_body).toBeDefined();
    }, PATIENT);
    const me = records.find((r) => r.url === `${origin}/api/me`);
    expect(me.status).toBe(200);
    expect(me.request_headers).toContainEqual(["authorization", "Bearer {{fronde:authorization}}"]);
    expect(me.response_body.text).toContain('"access_token":"{{fronde:access_token}}"');
    const echo = records.find((r) => r.url === `${origin}/api/echo`);
    expect(echo.request_headers).toContainEqual(["x-csrf-token", "{{fronde:x-csrf-token}}"]);
    expect(echo.request_body.text).toBe("password={{fronde:password}}");
    expect(echo.request_headers).toContainEqual(["cookie", "{{fronde:cookie}}"]);
    expect(JSON.stringify(records.map((r) => [r.url, r.request_headers, r.request_body]))).not.toMatch(
      /header-secret|csrf-secret|body-secret|cookie-secret/,
    );
  });

  test("runs a gateway request with the browser's cookies and the recorded token", async () => {
    const value = await node.value({
      type: "fetch",
      service: "bank",
      method: "POST",
      // The characters that mean something in a rule's pattern.
      url: `${origin}/api/echo?q=A*b|c^d`,
      headers: [
        ["authorization", "Bearer {{fronde:authorization}}"],
        ["referer", `${origin}/application`],
        ["cookie", "session=forged"],
      ],
      body: Buffer.from("hello").toString("base64"),
    });
    expect(value.status).toBe(200);
    expect(JSON.parse(decoded(value.body))).toEqual({
      authorization: "Bearer header-secret",
      cookie: "session=cookie-secret",
      origin,
      referer: `${origin}/application`,
      body: "hello",
    });
    // The same site under another name is another origin.
    const other = origin.replace("127.0.0.1", "localhost");
    const refused = await node.request({ type: "fetch", service: "bank", method: "GET", url: `${other}/api/me` });
    expect(refused.error).toMatchObject({ code: "origin_not_permitted", origin: other });
  });

  test("follows no redirect to an origin that is not allowed", async () => {
    // The browser of this test holds the permission for all sites, as after a screenshot.
    const result = await node.request({
      type: "fetch",
      service: "bank",
      method: "POST",
      url: `${origin}/leave`,
      body: Buffer.from("private").toString("base64"),
    });
    const other = origin.replace("127.0.0.1", "localhost");
    expect(result.error).toMatchObject({ code: "origin_not_permitted", origin: other });
    expect(hosts).not.toContain("localhost");
  });

  test("downloads a file that a click starts", async () => {
    const file = await node.value({ type: "page", action: "download", tab, selector: "a" });
    expect(file).toMatchObject({ filename: "export.csv", url: `${origin}/export.csv`, truncated: false });
    expect(decoded(file.body)).toContain("2026-12-08,12");
    const inline = await node.value({ type: "page", action: "download", tab, selector: "#inline" });
    expect(decoded(inline.body)).toBe("inline");
  });

  test("shows the node no secret that it typed, wherever the page puts it", async () => {
    const secret = "Tr0ub4dor & <3 staples";
    const { tab: vault } = await node.value({ type: "page", action: "open", url: `${origin}/vault` });
    const type = { type: "page", action: "type", tab: vault, text: secret, secret: true, submit: true };

    const visible = await node.request({ ...type, origin, selector: "[name=user]" });
    expect(visible.error?.code).toBe("invalid_request");
    const elsewhere = await node.request({ ...type, origin: "https://bank.example", selector: "[type=password]" });
    expect(elsewhere.error?.message).toContain(`origin "${origin}"`);

    await node.value({ ...type, origin, selector: "[type=password]" });
    await node.value({ type: "page", action: "wait", tab: vault, text: "No vault opens" });
    const text = await node.value({ type: "page", action: "snapshot", tab: vault, mode: "text" });
    expect(text.content).toBe("No vault opens with {{fronde:secret}}");
    expect(text.title).toBe("Vault of {{fronde:secret}}");
    expect(text.url).toBe(`${origin}/vault/open?user=&password={{fronde:secret}}`);
    const { tabs } = await node.value({ type: "page", action: "tabs" });
    const { records } = await node.value({ type: "requests", tab: vault });
    expect(JSON.stringify([tabs, records])).not.toMatch(/Tr0ub4dor|staples/);
  });

  test("exports the service's cookies after a click", async () => {
    const exported = node.value({ type: "export_cookies", service: "bank", origins: [origin] });
    await click("Copier");
    expect((await exported).cookies).toEqual([
      expect.objectContaining({ name: "session", value: "cookie-secret", http_only: true, same_site: "strict" }),
    ]);
  });

  test("forgets everything when the person unpairs", async () => {
    await click("Dissocier ce navigateur");
    await popup.getByText("Non appairé").waitFor();
    await vi.waitFor(() => expect(node.received.at(-1)).toEqual({ type: "unpair" }), PATIENT);
  });
});
