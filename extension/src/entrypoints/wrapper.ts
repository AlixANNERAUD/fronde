// Runs in the page's main world. Wraps `fetch` and `XMLHttpRequest` and posts a copy of each
// exchange to the relay script. It must never change what the page gets.
import { defineUnlistedScript } from "wxt/utils/define-unlisted-script";

const LIMIT = 2 * 1024 * 1024;
const TEXTUAL = /json|text\/(?!event-stream)|xml|javascript|x-www-form-urlencoded|graphql/i;

type Headers = [string, string][];

function post(report: Record<string, unknown>): void {
  const target = window.location.origin === "null" ? "*" : window.location.origin;
  window.postMessage({ frondeRecord: report }, target);
}

function bodyText(body: unknown): string | undefined {
  if (typeof body === "string") return body.slice(0, LIMIT);
  if (body instanceof URLSearchParams) return body.toString().slice(0, LIMIT);
  if (body instanceof FormData) {
    const pairs = [...body].flatMap(([name, value]): Headers => (typeof value === "string" ? [[name, value]] : []));
    return new URLSearchParams(pairs).toString().slice(0, LIMIT);
  }
  return undefined;
}

async function readText(message: Request | Response): Promise<{ text: string; truncated: boolean } | undefined> {
  const type = message.headers.get("content-type");
  if (type && !TEXTUAL.test(type)) {
    // An unread copy would keep the whole body in memory.
    void message.body?.cancel();
    return undefined;
  }
  const reader = message.body?.getReader();
  if (!reader) return undefined;
  const decoder = new TextDecoder();
  let text = "";
  for (;;) {
    const { done, value } = await reader.read();
    if (done) return { text: text + decoder.decode(), truncated: false };
    text += decoder.decode(value, { stream: true });
    if (text.length > LIMIT) {
      void reader.cancel();
      return { text: text.slice(0, LIMIT), truncated: true };
    }
  }
}

async function reportFetch(request: Request, copy: Request, given: unknown, response: Response): Promise<void> {
  const requestBody = bodyText(given) ?? (await readText(copy))?.text;
  const responseBody = response.type === "opaque" ? undefined : await readText(response);
  post({
    method: request.method,
    url: request.url,
    request_headers: [...request.headers],
    request_body: requestBody,
    status: response.status,
    response_headers: [...response.headers],
    response_body: responseBody?.text,
    response_truncated: responseBody?.truncated,
  });
}

function wrapFetch(): void {
  const original = window.fetch;
  window.fetch = function (this: unknown, input: RequestInfo | URL, init?: RequestInit): Promise<Response> {
    let request: Request;
    let copy: Request;
    try {
      request = new Request(input, init);
      copy = request.clone();
    } catch {
      // Let the original report the error, as it would without the wrapper.
      return original.call(window, input, init);
    }
    return original.call(window, request).then((response) => {
      try {
        void reportFetch(request, copy, init?.body, response.clone()).catch(() => undefined);
      } catch {
        // A body that cannot be copied is not recorded.
      }
      return response;
    });
  };
}

function wrapXmlHttpRequest(): void {
  const seen = new WeakMap<XMLHttpRequest, { method: string; url: string; headers: Headers }>();
  const { open, send, setRequestHeader } = XMLHttpRequest.prototype;

  XMLHttpRequest.prototype.open = function (this: XMLHttpRequest, ...args: unknown[]) {
    try {
      seen.set(this, { method: String(args[0]), url: new URL(String(args[1]), document.baseURI).href, headers: [] });
    } catch {
      seen.delete(this);
    }
    return Reflect.apply(open, this, args);
  } as typeof open;

  XMLHttpRequest.prototype.setRequestHeader = function (this: XMLHttpRequest, name: string, value: string) {
    setRequestHeader.call(this, name, value);
    seen.get(this)?.headers.push([name.toLowerCase(), value]);
  };

  XMLHttpRequest.prototype.send = function (this: XMLHttpRequest, body?: Document | XMLHttpRequestBodyInit | null) {
    const exchange = seen.get(this);
    if (exchange) {
      this.addEventListener(
        "loadend",
        () => {
          let text: string | undefined;
          if (this.responseType === "" || this.responseType === "text") text = this.responseText;
          else if (this.responseType === "json") text = JSON.stringify(this.response);
          const responseHeaders = this.getAllResponseHeaders()
            .trim()
            .split(/\r?\n/)
            .filter(Boolean)
            .map((line): [string, string] => {
              const colon = line.indexOf(":");
              return [line.slice(0, colon).toLowerCase(), line.slice(colon + 1).trim()];
            });
          post({
            method: exchange.method,
            url: exchange.url,
            request_headers: exchange.headers,
            request_body: bodyText(body),
            status: this.status,
            response_headers: responseHeaders,
            response_body: text?.slice(0, LIMIT),
            response_truncated: (text?.length ?? 0) > LIMIT,
          });
        },
        { once: true },
      );
    }
    send.call(this, body);
  };
}

export default defineUnlistedScript(() => {
  const marked = window as unknown as { frondeWrapped?: boolean };
  if (!marked.frondeWrapped) {
    marked.frondeWrapped = true;
    wrapFetch();
    wrapXmlHttpRequest();
  }
});
