/** A local store publishes a new revision before its subscribers read it. */
export function trackRevisions(counter = { version: 0 }) {
  const listeners = new Set<() => void>();
  return {
    snapshot: () => counter.version,
    subscribe(listener: () => void) {
      listeners.add(listener);
      return () => { listeners.delete(listener); };
    },
    bump() {
      counter.version += 1;
      for (const listener of listeners) listener();
    },
  };
}
