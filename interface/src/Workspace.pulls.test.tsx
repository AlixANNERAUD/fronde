import { act, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { App } from "./App";
import { FakeSocket } from "./test-socket";

const project = { project: "widget", github: "acme/widget", branch: "fronde/17-83f1521a", base: "main", base_commit: "b".repeat(40) };
const api = "https://api.github.com/repos/acme/widget";
const list = `${api}/pulls?state=open&head=acme%3Afronde%2F17-83f1521a&per_page=100`;
const sha = "a".repeat(40);
const repo = { full_name: "Acme/Widget" };
const pull = {
  number: 42, title: "Handle errors", draft: true, state: "open",
  head: { ref: "fronde/17-83f1521a", repo, sha }, base: { ref: "main", repo },
  html_url: "https://other.example/unsafe",
};

async function open(
  metadata: Response | ((signal?: AbortSignal | null) => Promise<Response>),
  remote: (url: string) => Response | Promise<Response> = () => Response.json([]),
  simple = false,
) {
  const calls: { url: string; options?: RequestInit }[] = [];
  vi.stubGlobal("fetch", async (url: string, options?: RequestInit) => {
    if (url === "/ws/files/17?path=" || url === "/ws/files/1?path=") return Response.json({ root: "/task", entries: [], truncated: false });
    if (url === "/ws/projects/17") return typeof metadata === "function" ? metadata(options?.signal) : metadata;
    calls.push({ url, options });
    return remote(url);
  });
  history.pushState(null, "", simple ? "/" : "/t/17");
  render(<App />);
  await act(async () => {
    const socket = FakeSocket.last();
    socket.open();
    socket.receive({ type: "hello", log_id: "task", last_seq: 0, thread: simple ? 1 : 17, simple });
  });
  await userEvent.click(screen.getByRole("button", { name: "Fichiers" }));
  if (!simple) {
    await userEvent.click(screen.getByRole("tab", { name: "Pull requests" }));
  }
  return calls;
}

const consult = async () => userEvent.click(await screen.findByRole("button", { name: "Consulter GitHub" }));

describe("the task's public pull requests", () => {
  beforeEach(() => FakeSocket.install());
  afterEach(() => {
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });

  it("shows the task first, then searches only its head without sending credentials", async () => {
    const calls = await open(Response.json(project));
    expect(await screen.findByText("acme/widget")).toBeTruthy();
    expect(screen.getByText("fronde/17-83f1521a")).toBeTruthy();
    expect(calls).toEqual([]);

    await consult();
    expect(await screen.findByText(/Aucune pull request ouverte/)).toBeTruthy();
    expect(calls).toEqual([{
      url: list,
      options: expect.objectContaining({
        credentials: "omit", referrerPolicy: "no-referrer", redirect: "error", cache: "no-store",
        method: "GET", headers: { Accept: "application/vnd.github+json" },
      }),
    }]);
  });

  it.each([
    [404, null, /aucune tâche/i],
    [401, null, /reconnecte/i],
    [200, { ...project, github: null }, /--github/],
    [200, { ...project, github: "user:secret@github.com/org/repo" }, /invalide/],
    [200, { ...project, github: "acme/.." }, /invalide/],
    [200, { ...project, github: "acme-/widget" }, /invalide/],
    [200, { ...project, github: "ac--me/widget" }, /invalide/],
    [200, { ...project, github: "ac_me/widget" }, /invalide/],
    [200, { ...project, github: "acme/widget\n" }, /invalide/],
    [200, { ...project, branch: "task\nother" }, /invalide/],
    [200, { ...project, branch: "fronde/../other" }, /invalide/],
    [200, { ...project, branch: "fronde/18-83f1521a" }, /invalide/],
    [200, { ...project, branch: "fronde/017-83f1521a" }, /invalide/],
    [200, { ...project, branch: "fronde/17-83F1521a" }, /invalide/],
    [200, { ...project, branch: "fronde/17-83f1521" }, /invalide/],
  ] as const)("never offers a lookup with untrusted or missing project metadata (%s, %j)", async (status, data, message) => {
    const calls = await open(Response.json(data, { status }));
    expect(await screen.findByText(message)).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Consulter GitHub" })).toBeNull();
    expect(document.body.textContent).not.toContain("secret");
    expect(calls).toEqual([]);
  });

  it.each([
    [404, /privé/],
    [401, /authentification/],
    [403, /refusé/],
    [429, /limite/],
  ] as const)("explains HTTP %s without echoing the response", async (status, message) => {
    await open(Response.json(project), () => new Response("sensitive details", { status }));
    await consult();
    expect((await screen.findByRole("alert")).textContent).toMatch(message);
    expect(document.body.textContent).not.toContain("sensitive details");
    expect(screen.getByRole("link", { name: /Ouvrir sur GitHub/ }).getAttribute("href")).toBe(
      "https://github.com/acme/widget/pulls?q=is%3Apr+is%3Aopen+head%3Afronde%2F17-83f1521a",
    );
  });

  it("does not mistake a fork or a different branch for this task", async () => {
    const calls = await open(Response.json(project), () => Response.json([
      { ...pull, head: { ...pull.head, repo: { full_name: "fork/widget" } } },
      { ...pull, head: { ...pull.head, ref: "other" } },
      { ...pull, base: { ...pull.base, repo: { full_name: "acme/other" } } },
    ]));
    await consult();
    expect(await screen.findByText(/Aucune pull request ouverte/)).toBeTruthy();
    expect(calls.map(({ url }) => url)).toEqual([list]);
  });

  it("links only to the matching repository and pull number, not the response's URL", async () => {
    await open(Response.json(project), url => Response.json(url === list ? [pull] : []));
    await consult();
    const link = await screen.findByRole("link", { name: /#42.*Handle errors/ });
    expect(link.getAttribute("href")).toBe("https://github.com/acme/widget/pull/42");
    expect(link.getAttribute("rel")).toContain("noreferrer");
    expect(screen.getByText("Brouillon")).toBeTruthy();
    expect(document.body.innerHTML).not.toContain("other.example");
  });

  it("keeps the integration out of the simple file viewer", async () => {
    const calls = await open(Response.json(project), undefined, true);
    expect(screen.queryByRole("tab", { name: "Pull requests" })).toBeNull();
    expect(calls).toEqual([]);
  });

  it("shows checks and commit statuses for the PR tip, reviews and same-repository references", async () => {
    const checks = `${api}/commits/${sha}/check-runs?filter=latest&per_page=100`;
    const status = `${api}/commits/${sha}/status?per_page=100`;
    const reviews = `${api}/pulls/42/reviews?per_page=100`;
    const calls = await open(Response.json(project), url => {
      if (url === list) return Response.json([{ ...pull, body: "Closes #12. See #12, org/else#13. <img src='unsafe'>" }]);
      if (url === checks) return Response.json({
        total_count: 3,
        check_runs: [
          { name: "build", head_sha: sha, status: "completed", conclusion: "success" },
          { name: "lint", head_sha: sha, status: "completed", conclusion: "failure", details_url: "https://other.example" },
          { name: "tests", head_sha: sha, status: "in_progress", conclusion: null },
        ],
      });
      if (url === status) return Response.json({
        sha, total_count: 1, statuses: [{ context: "deploy", state: "pending", target_url: "https://other.example" }],
      });
      if (url === reviews) return Response.json([
        { id: 8, user: { login: "sam" }, state: "CHANGES_REQUESTED", commit_id: "c".repeat(40) },
        { id: 9, user: { login: "alex" }, state: "APPROVED", commit_id: sha, body: "private reviewer text" },
      ]);
      return new Response(null, { status: 500 });
    });

    await consult();
    expect((await screen.findByText("lint")).closest("li")?.textContent).toContain("Échec");
    expect(screen.getByText("build").closest("li")?.textContent).toContain("Réussi");
    expect(screen.getByText("tests").closest("li")?.textContent).toContain("En cours");
    expect(screen.getByText("deploy").closest("li")?.textContent).toContain("En attente");
    expect(screen.getByRole("link", { name: /sam/ }).closest("li")?.textContent).toContain("autre commit");
    expect(screen.getByRole("link", { name: /alex/ }).getAttribute("href")).toBe(
      "https://github.com/acme/widget/pull/42#pullrequestreview-9",
    );
    expect(screen.getByText("Approuvée")).toBeTruthy();
    expect(screen.getByRole("link", { name: "#12" }).getAttribute("href")).toBe("https://github.com/acme/widget/issues/12");
    expect(screen.queryByRole("link", { name: "#13" })).toBeNull();
    expect(document.body.innerHTML).not.toMatch(/other\.example|private reviewer text|<img/);
    expect(calls.map(({ url }) => url).sort()).toEqual([list, checks, status, reviews].sort());
    for (const { options } of calls) {
      expect(options).toMatchObject({ method: "GET", credentials: "omit", redirect: "error", referrerPolicy: "no-referrer" });
    }
  });

  it("keeps the pull visible and marks partial results instead of reporting green CI", async () => {
    await open(Response.json(project), url => {
      if (url === list) return Response.json([pull]);
      if (url.includes("/check-runs?")) return new Response(null, { status: 403 });
      if (url.includes("/status?")) return Response.json({
        sha, total_count: 2, statuses: [{ context: "external", state: "success" }],
      });
      return Response.json([], { headers: { Link: '<https://other.example/>; rel="next"' } });
    });
    await consult();
    expect(await screen.findByText(/Vérifications indisponibles/)).toBeTruthy();
    expect(screen.getByText("external")).toBeTruthy();
    expect(screen.getByText(/Statuts incomplets/)).toBeTruthy();
    expect(screen.getByText(/Revues incomplètes/)).toBeTruthy();
    expect(screen.getByRole("link", { name: /#42/ })).toBeTruthy();
    expect(document.body.innerHTML).not.toContain("other.example");
  });

  it("does not fetch an arbitrary path or show data from a mismatched SHA", async () => {
    const calls = await open(Response.json(project), url => {
      if (url === list) return Response.json([pull]);
      if (url.includes("/check-runs?")) return Response.json({
        total_count: 1,
        check_runs: [{ name: "other task", head_sha: "b".repeat(40), status: "completed", conclusion: "success" }],
      });
      if (url.includes("/status?")) return Response.json({ sha: "b".repeat(40), total_count: 0, statuses: [] });
      return Response.json([]);
    });
    await consult();
    expect(await screen.findByText(/Vérifications indisponibles/)).toBeTruthy();
    expect(screen.getByText(/Statuts indisponibles/)).toBeTruthy();
    expect(screen.queryByText("other task")).toBeNull();
    expect(calls).toHaveLength(4);
  });

  it("rejects a malformed pull number or head before requesting details", async () => {
    const calls = await open(Response.json(project), () => Response.json([{ ...pull, head: { ...pull.head, sha: "../issues" } }]));
    await consult();
    expect((await screen.findByRole("alert")).textContent).toContain("invalide");
    expect(calls.map(({ url }) => url)).toEqual([list]);
  });

  it("lets the owner choose the pull when the branch targets two bases", async () => {
    const second = { ...pull, number: 44, base: { ...pull.base, ref: "stable" }, head: { ...pull.head, sha: "d".repeat(40) } };
    const calls = await open(Response.json(project), url => {
      if (url === list) return Response.json([pull, second]);
      if (url.includes("/check-runs?")) return Response.json({ total_count: 0, check_runs: [] });
      if (url.includes("/status?")) return Response.json({ sha: second.head.sha, total_count: 0, statuses: [] });
      return Response.json([]);
    });
    await consult();
    expect(await screen.findByText("stable")).toBeTruthy();
    expect(calls.map(({ url }) => url)).toEqual([list]);
    await userEvent.click(screen.getByRole("button", { name: /Détails de la PR #44/ }));
    expect(await screen.findByText(/Aucune vérification/)).toBeTruthy();
    expect(calls.map(({ url }) => url)).toContain(`${api}/pulls/44/reviews?per_page=100`);
    expect(calls.map(({ url }) => url).join(" ")).not.toContain(sha);
  });

  it("stops work when the tab closes while GitHub is still responding", async () => {
    let finish!: (response: Response) => void;
    const calls = await open(Response.json(project), () => new Promise(resolve => { finish = resolve; }));
    await consult();
    await userEvent.click(screen.getByRole("button", { name: "Fermer le panneau" }));
    expect(calls[0]?.options?.signal?.aborted).toBe(true);
    await act(async () => finish(Response.json([pull])));
    expect(calls.map(({ url }) => url)).toEqual([list]);
  });

  it("offers a private repository fallback before any anonymous API request", async () => {
    const calls = await open(Response.json(project));
    const direct = await screen.findByRole("link", { name: /Ouvrir sur GitHub/ });
    expect(direct.getAttribute("href")).toBe("https://github.com/acme/widget/pulls?q=is%3Apr+is%3Aopen+head%3Afronde%2F17-83f1521a");
    expect(direct.getAttribute("rel")).toContain("noreferrer");
    expect(calls).toEqual([]);
  });

  it("does not claim absence on an incomplete page or chase the Link header", async () => {
    const calls = await open(Response.json(project), () => Response.json([], {
      headers: { Link: '<https://other.example/>; rel="next"' },
    }));
    await consult();
    expect(await screen.findByText(/Liste incomplète/)).toBeTruthy();
    expect(screen.queryByText(/Aucune pull request ouverte/)).toBeNull();
    expect(calls.map(({ url }) => url)).toEqual([list]);
  });

  it("rejects a completed run with an invalid status instead of displaying a false pass", async () => {
    await open(Response.json(project), url => {
      if (url === list) return Response.json([pull]);
      if (url.includes("/check-runs?")) return Response.json({
        total_count: 1, check_runs: [{ name: "test", head_sha: sha, status: "success", conclusion: "failure" }],
      });
      if (url.includes("/status?")) return Response.json({ sha, total_count: 0, statuses: [] });
      return Response.json([]);
    });
    await consult();
    expect((await screen.findByText("test")).closest("li")?.textContent).toContain("Inconnu");
    expect(screen.queryByText("Réussi")).toBeNull();
  });

  it("uses the registered slug grammar without stripping a repository suffix", async () => {
    const calls = await open(Response.json({ ...project, github: "Ac-me/.widget_2.git" }));
    expect(await screen.findByText("Ac-me/.widget_2.git")).toBeTruthy();
    await consult();
    expect(await screen.findByText(/Aucune pull request ouverte/)).toBeTruthy();
    expect(calls.map(({ url }) => url)).toEqual([
      "https://api.github.com/repos/Ac-me/.widget_2.git/pulls?state=open&head=Ac-me%3Afronde%2F17-83f1521a&per_page=100",
    ]);
  });

  it("does not mistake states from another endpoint for a passed check or approved review", async () => {
    await open(Response.json(project), url => {
      if (url === list) return Response.json([pull]);
      if (url.includes("/check-runs?")) return Response.json({
        total_count: 2,
        check_runs: [
          { name: "typed check", head_sha: sha, status: "completed", conclusion: "APPROVED" },
          { name: "conflicting check", head_sha: sha, status: "in_progress", conclusion: "success" },
        ],
      });
      if (url.includes("/status?")) return Response.json({
        sha, total_count: 2, statuses: [
          { context: "legacy", state: "APPROVED" },
          { context: "missing", state: ["success"] },
        ],
      });
      return Response.json([
        { id: 8, user: { login: "sam" }, state: "success", commit_id: sha },
        { id: 9, user: { login: "jules" }, state: "APPROVED", commit_id: null },
      ]);
    });

    await consult();
    for (const name of ["typed check", "conflicting check", "legacy", "missing"]) {
      expect((await screen.findByText(name)).closest("li")?.textContent).toContain("Inconnu");
    }
    for (const name of ["sam", "jules"]) {
      expect(screen.getByRole("link", { name }).closest("li")?.textContent).toContain("Inconnu");
    }
    expect(screen.queryByText("Réussi")).toBeNull();
    expect(screen.queryByText("Approuvée")).toBeNull();
  });

  it("shows truncation and processes only 100 items per response", async () => {
    const calls = await open(Response.json(project), url => url === list
      ? Response.json(Array.from({ length: 101 }, (_, index) => ({ ...pull, number: index + 1 })))
      : new Response(null, { status: 500 }));
    await consult();
    expect(await screen.findByText(/Liste incomplète/)).toBeTruthy();
    expect(screen.getByRole("button", { name: "Détails de la PR #100" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Détails de la PR #101" })).toBeNull();
    expect(calls.map(({ url }) => url)).toEqual([list]);
  });

  it("stops a large GitHub response without trusting Content-Length", async () => {
    const cancel = vi.fn();
    const chunk = new Uint8Array(1024 * 1024).fill(0x20);
    let reads = 0;
    const stream = new ReadableStream<Uint8Array>({
      pull: controller => {
        if (reads++ === 10) controller.close();
        else controller.enqueue(chunk);
      },
      cancel,
    });
    const calls = await open(Response.json(project), () => new Response(stream, {
      headers: { "Content-Type": "application/json", "Content-Length": "2" },
    }));
    await consult();
    expect((await screen.findByRole("alert")).textContent).toContain("trop volumineuse");
    expect(cancel).toHaveBeenCalledOnce();
    expect(calls.map(({ url }) => url)).toEqual([list]);
  });

  it("rejects oversized metadata even when the repository and branch look valid", async () => {
    const calls = await open(Response.json({ ...project, padding: "a".repeat(20 * 1024) }));
    expect(await screen.findByText(/trop volumineuses/)).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Consulter GitHub" })).toBeNull();
    expect(calls).toEqual([]);
  });

  it("times out if the node does not return the task metadata", async () => {
    const clock = new AbortController();
    vi.spyOn(AbortSignal, "timeout").mockReturnValue(clock.signal);
    const calls = await open(signal => new Promise((_, reject) => {
      signal?.addEventListener("abort", () => reject(signal.reason));
    }));
    expect(screen.getByText("Lecture du projet…")).toBeTruthy();
    await act(async () => clock.abort());
    expect(await screen.findByText(/Le projet est indisponible/)).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Consulter GitHub" })).toBeNull();
    expect(calls).toEqual([]);
  });
});
