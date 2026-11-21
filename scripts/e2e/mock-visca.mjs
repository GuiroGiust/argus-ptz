/**
 * Mock VISCA-over-IP PTZ endpoint.
 *
 * Usage: node mock-visca.mjs <port> <logfile>
 *
 * Logs every received command as one JSON line and replies with raw VISCA
 * payloads (no IP transport header), which is what the app expects.
 */
import dgram from "node:dgram";
import fs from "node:fs";

const port = Number(process.argv[2] || 52381);
const logfile = process.argv[3] || "argus-e2e-visca.jsonl";

fs.writeFileSync(logfile, "");

const server = dgram.createSocket("udp4");

function send(payload, rinfo) {
  server.send(payload, rinfo.port, rinfo.address);
}

server.on("message", (msg, rinfo) => {
  const payload = msg[0] === 0x01 && msg.length >= 8 ? msg.slice(8) : msg;

  const hex = Array.from(payload)
    .map((b) => b.toString(16).padStart(2, "0"))
    .join(" ");
  fs.appendFileSync(logfile, JSON.stringify({ t: Date.now(), hex }) + "\n");

  if (payload[1] === 0x09) {
    if (payload[2] === 0x06 && payload[3] === 0x12) {
      send(Buffer.from([0x90, 0x50, 0, 0, 0, 0, 0, 0, 0, 0, 0xff]), rinfo);
    } else if (payload[2] === 0x04 && payload[3] === 0x47) {
      send(Buffer.from([0x90, 0x50, 0x00, 0x00, 0x00, 0x00, 0xff]), rinfo);
    } else {
      send(Buffer.from([0x90, 0x50, 0x00, 0xff]), rinfo);
    }
  } else {
    send(Buffer.from([0x90, 0x41, 0xff]), rinfo);
    send(Buffer.from([0x90, 0x51, 0xff]), rinfo);
  }
});

server.on("listening", () => {
  const addr = server.address();
  console.log(`mock-visca listening ${addr.address}:${addr.port}`);
});

function shutdown() {
  try {
    server.close();
  } catch {
    // ignore
  }
  process.exit(0);
}

process.on("SIGTERM", shutdown);
process.on("SIGINT", shutdown);

server.bind(port, "127.0.0.1");
