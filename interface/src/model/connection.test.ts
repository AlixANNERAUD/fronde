import { describe, expect, it } from "vitest";
import { Connection } from "./connection";

describe("connection", () => {
  it("goes to sign in on 4401, with no retry afterwards", () => {
    const connection = new Connection();
    connection.onClose(1006);
    expect(connection.onClose(4401)).toEqual({ type: "sign_in" });
    expect(connection.onClose(1006)).toEqual({ type: "sign_in" });
    expect(connection.onVisible()).toBe(false);
    expect(connection.onRetry()).toBe(false);
  });

  it("doubles the delay to thirty seconds, until a hello", () => {
    const connection = new Connection();
    const delays = Array.from({ length: 8 }, () => {
      const action = connection.onClose(1006);
      expect(connection.onRetry()).toBe(true);
      // Opening alone proves nothing: a proxy with the backend down also opens.
      connection.onOpen();
      return action.type === "retry" ? action.delay : 0;
    });
    expect(delays).toEqual([1000, 2000, 4000, 8000, 16000, 30000, 30000, 30000]);
    connection.onHello();
    expect(connection.onClose(1006)).toEqual({ type: "retry", delay: 1000 });
  });

  it("retries at once, from the first delay, when the page comes back", () => {
    const connection = new Connection();
    expect(connection.onVisible()).toBe(false);
    connection.onOpen();
    expect(connection.onVisible()).toBe(false);
    for (let attempt = 0; attempt < 5; attempt += 1) {
      connection.onClose(1006);
      connection.onRetry();
    }
    connection.onClose(1006);
    expect(connection.onVisible()).toBe(true);
    // The pending timer finds the connection already retried.
    expect(connection.onRetry()).toBe(false);
    expect(connection.onClose(1006)).toEqual({ type: "retry", delay: 1000 });
  });
});
