// The Linux recovery test uses the same upload, chat and download routes as the page.
// Node's built-ins allow an explicit Origin on the WebSocket. No package install.
import assert from "node:assert/strict";
import { on, once } from "node:events";

const [mode, origin] = process.argv.slice(2);
assert.ok(mode === "seed" || mode === "replay");
assert.match(origin, /^http:\/\/127\.0\.0\.1:[0-9]+$/);
const headers = { Origin: origin };
const text = "Vérifie le billet du train.";
const name = "ticket.bin";
const bytes = Buffer.from([0, 0x54, 0x47, 0x56, 13, 10, 0xff, 0x80, 0]);

let upload;
if (mode === "seed") {
  const response = await fetch(`${origin}/ws/attachments?name=${name}`, {
    method: "POST", headers, body: bytes, redirect: "error",
  });
  assert.equal(response.status, 201);
  upload = await response.json();
  assert.equal(upload.name, name);
  assert.equal(upload.size, bytes.length);
  assert.ok(upload.id);
}

const socket = new WebSocket(origin.replace("http:", "ws:") + "/ws", { headers });
const signal = AbortSignal.timeout(10_000);
const incoming = on(socket, "message", { close: ["close"], signal });
const send = (message) => socket.send(JSON.stringify(message));
let hello;
const entries = [];
try {
  await once(socket, "open", { signal });
  send({ type: "hello", thread: 1, last_seq: 0 });
  for await (const [frame] of incoming) {
    const message = JSON.parse(frame.data);
    if (message.type === "threads" || message.type === "usage") continue;
    if (!hello) {
      assert.equal(message.type, "hello");
      assert.equal(message.thread, 1);
      assert.ok(message.log_id);
      hello = message;
      if (mode === "seed") {
        assert.equal(hello.last_seq, 0);
        send({ type: "send", thread: 1, text, attachments: [upload.id] });
      } else {
        assert.ok(hello.last_seq > 0, "Restored conversation is empty");
      }
      continue;
    }
    assert.equal(message.type, "entry");
    assert.equal(message.seq, entries.length + 1);
    entries.push(message);
    if (message.event.type === "turn_ended") break;
  }
} finally {
  socket.close();
}

// A deliberately absent adapter must fail, not produce a pretend provider response.
assert.equal(entries.at(-1)?.event.type, "turn_ended");
assert.equal(entries.at(-1).event.outcome, "error");
const messages = entries.filter(({ event }) => event.type === "user");
assert.equal(messages.length, 1);
const saved = messages[0].event;
assert.equal(saved.text, text);
assert.equal(saved.attachments.length, 1);
if (mode === "seed") {
  assert.deepEqual(saved.attachments, [upload]);
} else {
  assert.equal(entries.length, hello.last_seq);
  const id = encodeURIComponent(saved.attachments[0].id);
  const response = await fetch(`${origin}/ws/attachments/${id}`, { headers, redirect: "error" });
  assert.equal(response.status, 200);
  assert.deepEqual(Buffer.from(await response.arrayBuffer()), bytes);
}
// Python compares the entire replay, including the log id, timestamps and file metadata.
console.log(JSON.stringify({ log: hello.log_id, entries }));
