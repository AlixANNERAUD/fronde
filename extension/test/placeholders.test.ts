import { describe, expect, test } from "vitest";
import {
  MAX_SECRET_CHARACTERS,
  MAX_SECRETS,
  redactHeaders,
  redactText,
  substitute,
  Vault,
} from "../src/placeholders.ts";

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

  test("replaces the short names of a password, a PIN and a one-time code", () => {
    const vault = new Vault();
    expect(redactText(origin, "user=ann&pass=a1&pwd=b2&PIN=c3&otp=d4", vault)).toBe(
      "user=ann&pass={{fronde:pass}}&pwd={{fronde:pwd}}&PIN={{fronde:pin}}&otp={{fronde:otp}}",
    );
    expect(redactText(origin, '{"pin":"1234","otp":"567890"}', vault)).toBe(
      '{"pin":"{{fronde:pin}}","otp":"{{fronde:otp}}"}',
    );
    const other = "shipping=slow&passenger=2&compass=north";
    expect(redactText(origin, other, vault)).toBe(other);
  });

  test("replaces web tokens under any name, each one under its own", () => {
    const vault = new Vault();
    const other = `${token}b3RoZXI`;
    const redacted = redactText(origin, `{"data":"${token}","more":"${other}","again":"${token}"}`, vault);
    const [, first, second, third] = /^\{"data":"\{\{fronde:(jwt-[0-9a-f]{8})\}\}","more":"\{\{fronde:(jwt-[0-9a-f]{8})\}\}","again":"\{\{fronde:(jwt-[0-9a-f]{8})\}\}"\}$/.exec(
      redacted,
    )!;
    expect(second).not.toBe(first);
    expect(third).toBe(first);
    expect([vault.lookup(origin, first!), vault.lookup(origin, second!)]).toEqual([token, other]);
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

  test("keeps a bounded number of bounded values, the newest ones", () => {
    const full = new Vault();
    full.remember(origin, "long", "x".repeat(MAX_SECRET_CHARACTERS + 1));
    expect(full.lookup(origin, "long")).toBeUndefined();
    for (let index = 0; index <= MAX_SECRETS; index++) full.remember(origin, `name-${index}`, "v");
    expect(full.lookup(origin, "name-0")).toBeUndefined();
    expect(full.lookup(origin, "name-1")).toBe("v");
    // A stored value is older than every value seen since the start.
    full.load([[`${origin} stored`, "v"]]);
    expect(full.lookup(origin, "stored")).toBeUndefined();
    expect(full.lookup(origin, `name-${MAX_SECRETS}`)).toBe("v");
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
