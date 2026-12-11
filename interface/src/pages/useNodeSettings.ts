import { useCallback, useEffect, useRef, useState } from "react";
import { useLanguage } from "../Language";
import { change, loadSettings, signingIn, type Settings } from "../model/settings";

export type SectionName = "settings" | "connections" | "administration";
export type Act = (method: "POST" | "DELETE", path: string, body?: unknown) => Promise<string | undefined>;

const POLL = 2_000;

/** Keep the node's answers and pending writes for this signed-in workspace, not for one form. */
export function useNodeSettings(section: SectionName | undefined) {
  const { t, language } = useLanguage();
  const [data, setData] = useState<Settings>();
  const [failed, setFailed] = useState(false);
  const [busy, setBusy] = useState<ReadonlySet<string>>(() => new Set());
  const writing = useRef(new Set<string>());
  const pending = useRef<{ controller: AbortController; request: Promise<void> } | null>(null);
  const session = useRef<AbortController | null>(null);

  useEffect(() => {
    const lifetime = new AbortController();
    session.current = lifetime;
    return () => {
      lifetime.abort();
      pending.current?.controller.abort();
      pending.current = null;
      session.current = null;
    };
  }, []);

  const reload = useCallback(() => {
    if (!session.current || session.current.signal.aborted) return;
    // A superseded response must not restore old data or trigger a stale sign-in redirect.
    pending.current?.controller.abort();
    const controller = new AbortController();
    const { signal } = controller;
    const request = loadSettings(signal).then(
      (loaded) => {
        if (pending.current?.request !== request || signal.aborted) return;
        if (loaded) setData(loaded);
        setFailed(false);
      },
      () => {
        if (pending.current?.request === request && !signal.aborted) setFailed(true);
      },
    ).finally(() => {
      if (pending.current?.request === request) pending.current = null;
    });
    pending.current = { controller, request };
    return request;
  }, []);

  useEffect(() => {
    if (section) void reload();
  }, [section, reload]);

  const polling = section === "connections" && signingIn(data);
  useEffect(() => {
    if (!polling) return;
    const timer = setInterval(() => {
      // A slow connection must not let each poll supersede the previous one.
      if (!pending.current) void reload();
    }, POLL);
    return () => clearInterval(timer);
  }, [polling, reload]);

  const act: Act = useCallback(
    async (method, path, body) => {
      const signal = session.current?.signal;
      if (!signal || signal.aborted) return undefined;
      // The row is the resource: e.g. accounts/work/sign-in and accounts/work/token edit it.
      const resource = path.split("/").slice(0, 2).join("/");
      if (writing.current.has(resource)) return t.changeFailed;
      writing.current.add(resource);
      setBusy(new Set(writing.current));
      try {
        const error = await change(method, path, body, language, signal);
        if (signal.aborted) return undefined;
        await reload();
        // Another write or navigation may have asked for a newer answer. Keep the row
        // locked until the rendered settings catch up.
        while (pending.current && !signal.aborted) await pending.current.request;
        return signal.aborted ? undefined : error;
      } finally {
        if (!signal.aborted) {
          writing.current.delete(resource);
          setBusy(new Set(writing.current));
        }
      }
    },
    [reload, t, language],
  );

  return { data, failed, busy, act };
}

export type NodeSettings = ReturnType<typeof useNodeSettings>;
