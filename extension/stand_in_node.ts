// A stand-in for the node, for checks by hand in a real browser. It accepts every pairing code,
// sends each line of its input as a request and prints what the extension answers.
// Run: npm run stand-in-node -- [port]
import { createInterface } from "node:readline";
import { WebSocket, WebSocketServer } from "ws";
import { PROTOCOL_VERSION } from "./src/protocol.ts";

const port = Number(process.argv[2] ?? 8484);
let socket: WebSocket | undefined;
let next = 0;

const server = new WebSocketServer({
  host: "127.0.0.1",
  port,
  path: "/ws/browser",
  verifyClient: ({ origin }: { origin?: string }) =>
    origin === undefined || /^(chrome|moz)-extension:\/\/[a-zA-Z0-9-]+$/.test(origin),
});

server.on("connection", (accepted) => {
  socket = accepted;
  console.log("The extension connected.");
  accepted.on("close", () => console.log("The connection closed."));
  accepted.on("message", (data) => {
    const message = JSON.parse(String(data));
    const answer = { pair: { type: "paired", device_id: "d1", device_token: "stand-in" }, hello: { type: "welcome" } };
    if (message.type === "ping") return accepted.send('{"type":"pong"}');
    if (message.type in answer) {
      const result = message.protocol === PROTOCOL_VERSION
        ? answer[message.type as keyof typeof answer]
        : { type: "refused", reason: "unsupported_protocol" };
      return accepted.send(JSON.stringify(result));
    }
    if (message.type !== "result") return;
    // A body is base64 in the protocol: print its start as text.
    const body = message.value?.body;
    if (typeof body === "string") message.value.body = Buffer.from(body, "base64").toString().slice(0, 2000);
    console.log(JSON.stringify(message, null, 2));
  });
});

createInterface({ input: process.stdin }).on("line", (line) => {
  if (!line.trim()) return;
  if (socket?.readyState !== WebSocket.OPEN) return console.log("The extension is not connected.");
  try {
    socket.send(JSON.stringify({ id: `r${++next}`, ...JSON.parse(line) }));
  } catch {
    console.log("Type one JSON request on one line.");
  }
});

console.log(`Pair the extension with http://127.0.0.1:${port} and any code, then type requests.`);
