import { describe, expect, test } from "vitest";
import { redactHeaders, redactText, substitute, Vault } from "../src/placeholders.ts";

const origin = "https://api.example";
const token = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxIn0.c2lnbmF0dXJl";

describe("headers", () => {
  test("replaces credentials and keeps the scheme", () => {
    const vault = new Vault();
    const redacted = redactHeaders(
      origin,
      [
        ["Authorization", "Bearer abc123"],
        ["Cookie", "session=zzz"],
        ["Set-Cookie", "id=yyy; HttpOnly"],
        ["X-CSRF-Token", "t0k"],
        ["Accept", "application/json"],
        ["Access-Control-Allow-Credentials", "true"],
      ],
      vault,
    );
    expect(redacted).toEqual([
      ["authorization", "Bearer {{fronde:authorization}}"],
      ["cookie", "{{fronde:cookie}}"],
      ["set-cookie", "{{fronde:cookie}}"],
      ["x-csrf-token", "{{fronde:x-csrf-token}}"],
      ["accept", "application/json"],
      ["access-control-allow-credentials", "true"],
    ]);
    expect(JSON.stringify(redacted)).not.toMatch(/abc123|zzz|yyy|t0k/);
    expect(vault.lookup(origin, "authorization")).toBe("abc123");
    expect(vault.lookup(origin, "cookie")).toBeUndefined();
  });
});

describe("bodies and addresses", () => {
  test("replaces secret JSON members, nested ones too", () => {
    const vault = new Vault();
    const body = '{"user":"ann","data":{"access_token":"a\\"b","refreshToken": "r","password":"p w"},"amount":"12"}';
    expect(redactText(origin, body, vault)).toBe(
      '{"user":"ann","data":{"access_token":"{{fronde:access_token}}","refreshToken": "{{fronde:refreshtoken}}",' +
        '"password":"{{fronde:password}}"},"amount":"12"}',
    );
    expect(vault.lookup(origin, "access_token")).toBe('a"b');
  });

  test("leaks nothing from a body that was cut", () => {
    for (const body of ['{"access_token":"abcdef', '{"access_token":"abcdef\\']) {
      expect(redactText(origin, body, new Vault())).not.toContain("abcdef");
    }
  });

  test("replaces secrets in queries and form bodies", () => {
    const vault = new Vault();
    expect(redactText(origin, `${origin}/a?page=2&access_token=x%2By#id_token=z`, vault)).toBe(
      `${origin}/a?page=2&access_token={{fronde:access_token}}#id_token={{fronde:id_token}}`,
    );
    expect(vault.lookup(origin, "access_token")).toBe("x+y");
    expect(redactText(origin, "username=ann&password=hunter2", vault)).toBe(
      "username=ann&password={{fronde:password}}",
    );
  });

  test("replaces web tokens under any name", () => {
    expect(redactText(origin, `{"data":"${token}"}`, new Vault())).toBe('{"data":"{{fronde:jwt}}"}');
  });
});

describe("substitution", () => {
  const vault = new Vault();
  vault.remember(origin, "authorization", "a/b c");

  test("puts the value back, also where braces were percent-encoded", () => {
    expect(substitute(origin, "Bearer {{fronde:authorization}}", vault)).toBe("Bearer a/b c");
    expect(substitute(origin, "?k={{fronde:authorization}}", vault, true)).toBe("?k=a%2Fb%20c");
    expect(substitute(origin, "?k=%7B%7Bfronde%3Aauthorization%7D%7D", vault)).toBe("?k=a%2Fb%20c");
  });

  test("never sends a value to another origin", () => {
    expect(() => substitute("https://evil.example", "{{fronde:authorization}}", vault)).toThrow(
      expect.objectContaining({ code: "unknown_placeholder" }),
    );
  });

  test("tells the storage about new values only", () => {
    const saved: number[] = [];
    const stored = new Vault((entries) => saved.push(entries.length));
    stored.remember(origin, "token", "1");
    stored.remember(origin, "token", "1");
    stored.remember(origin, "token", "{{fronde:token}}");
    expect(saved).toEqual([1]);
  });
});
