// One-shot Linux CLI pairing, not the persistent WSS client (which uses public roots).
import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { randomUUID } from "node:crypto";
import { once } from "node:events";
import { readFileSync } from "node:fs";
import { request } from "node:https";
import { connect } from "node:net";
import { text } from "node:stream/consumers";
import { createServer } from "node:tls";
import { promisify } from "node:util";

function send(url, ca, headers, body) {
  const options = {
    ca, rejectUnauthorized: true, agent: false,
    headers, method: body === undefined ? "GET" : "POST",
    signal: AbortSignal.timeout(10_000),
  };
  return new Promise((resolve, reject) => {
    const req = request(url, options, (res) => {
      text(res).then((body) => resolve({ status: res.statusCode, headers: res.headers, body }), reject);
    });
    req.on("error", reject);
    req.end(body);
  });
}

export async function verify({ target, certs, fronde, config, person }) {
  let step = "fixture setup";
  let proxy;
  try {
    const password = /^Added smoke\. Password \(shown once\): (\S+)$/m.exec(person)?.[1];
    assert(password);
    const ca = readFileSync(`${certs}/ca.pem`);
    const key = readFileSync(`${certs}/server.key`);
    const cert = readFileSync(`${certs}/server.pem`);
    // Terminate TLS only. Central must see the original Host, including the ephemeral port.
    proxy = createServer({ key, cert, handshakeTimeout: 5000 }, (client) => {
      const upstream = connect(target);
      client.on("error", () => upstream.destroy());
      upstream.on("error", () => client.destroy());
      client.on("close", () => upstream.destroy());
      client.setTimeout(30_000, () => client.destroy());
      client.pipe(upstream).pipe(client);
    });
    proxy.listen(0, "127.0.0.1");
    await once(proxy, "listening");
    const origin = `https://127.0.0.1:${proxy.address().port}`;
    const login = (source) => send(`${origin}/central/sign-in`, ca, {
      "Content-Type": "application/x-www-form-urlencoded", Origin: source,
    }, new URLSearchParams({ name: "smoke", password }).toString());

    step = "reject HTTP Origin";
    const denied = await login(origin.replace("https:", "http:"));
    assert(denied.status === 403 && !denied.headers["set-cookie"]);

    step = "HTTPS sign-in";
    const signedIn = await login(origin);
    assert(signedIn.status === 303 && signedIn.headers.location === "/");
    const session = signedIn.headers["set-cookie"].find((s) => s.startsWith("fronde_central="));
    const [cookie, ...flags] = session.split("; ");
    assert(flags.includes("Secure") && flags.includes("HttpOnly"));
    const headers = { Cookie: cookie, Origin: origin };

    step = "private pairing page";
    const page = await send(`${origin}/central/pair`, ca, headers, "");
    assert(page.status === 200 && page.headers["cache-control"] === "no-store");
    const code = /<p class="code">([A-Z0-9]{4}-[A-Z0-9]{4}-[A-Z0-9]{4})<\/p>/.exec(page.body)?.[1];
    assert(code && page.body.includes(`fronde link ${origin} --code ${code} `));

    step = "fronde link";
    const before = readFileSync(config, "utf8").trimEnd();
    // This process must keep serving the proxy while the CLI is running.
    await promisify(execFile)(fronde, [
      "link", origin, "--code", code, "--name", "fixture", "--link-name", "smoke", "--config", config,
    ], {
      env: { HOME: process.env.HOME, SSL_CERT_FILE: `${certs}/ca.pem` },
      timeout: 30_000, killSignal: "SIGKILL",
    });

    step = "stored token reference";
    const expected = `[links.smoke]\nroutes = ["${origin}"]\ntoken = { stored = "smoke" }`;
    assert(readFileSync(config, "utf8").trimEnd() === `${before}\n\n${expected}`);

    step = "reject redeemed code";
    const replay = await send(`${origin}/node/pair`, ca, { "Content-Type": "application/json" },
      JSON.stringify({ code, node_id: randomUUID(), name: "duplicate", platform: "linux" }));
    assert(replay.status === 403);

    step = "one owned, offline node";
    const home = await send(`${origin}/central/`, ca, headers);
    assert(home.status === 200 && home.body.includes("<strong>fixture</strong>"));
    assert(home.body.match(/action="\/central\/open"/g)?.length === 1);
    assert((await send(`${origin}/`, ca, headers)).status === 503);
  } catch {
    // The raw error can include the password, session, HTML or CLI argument list.
    throw new Error(`HTTPS pairing failed at: ${step}`);
  } finally {
    proxy?.close();
  }
}

if (process.argv[1] === import.meta.filename) {
  await verify({
    target: { host: "central", port: 8485 }, certs: "/tls",
    fronde: "/app/fronde", config: "/edit/fronde.toml", person: await text(process.stdin),
  });
}
