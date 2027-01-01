// Checks that RequestParser gives each generated connection one body framing, in both editions.
// Usage: node .cursor/skills/verify-http1-framing/check.mjs
import { spawnSync } from "node:child_process";
import { cpSync, copyFileSync, mkdirSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const skill = dirname(fileURLToPath(import.meta.url));
const root = join(skill, "../../..");
const rustManifest = join(skill, "rust/Cargo.toml");
const bloodSources = join(root, "verify/http1_framing");

// Blood builds a package that depends on hokuchi only inside a workspace that lists both.
// The repository workspace is the published Blood package list, so this check stages its own.
function stageBlood() {
  const dir = join(root, "target/verify-http1-framing");
  rmSync(dir, { recursive: true, force: true });
  mkdirSync(join(dir, "http1_framing"), { recursive: true });
  cpSync(join(root, "blood"), join(dir, "blood"), {
    recursive: true,
    filter: (path) => !path.endsWith("_tests.blood"),
  });
  copyFileSync(join(bloodSources, "http1_framing.blood"), join(dir, "http1_framing/http1_framing.blood"));
  copyFileSync(join(bloodSources, "package.blood"), join(dir, "http1_framing/package.blood"));
  writeFileSync(join(dir, "workspace.blood"), 'Workspace {\n    toolchain: "0.0.26"\n    members: ["blood", "http1_framing"]\n}\n');
  return join(dir, "http1_framing");
}

const NEXT = "GET /next HTTP/1.1\r\nHost: a\r\n\r\n";

function hex(bytes) {
  return Buffer.from(bytes).toString("hex");
}

function request({ method = "POST", version = "HTTP/1.1", headers = [], body = "", close = false }) {
  const lines = [`${method} / ${version}`, "Host: a", ...headers];
  if (close) lines.push("Connection: close");
  return `${lines.join("\r\n")}\r\n\r\n${body}`;
}

function cases() {
  const out = [];
  const add = (name, text) => out.push({ name, bytes: Buffer.from(text, "latin1") });

  const bodiesForLength = [
    { headers: [], body: "", note: "no body headers" },
    { headers: ["Content-Length: 0"], body: "", note: "length 0" },
    { headers: ["Content-Length: 2"], body: "hi", note: "length 2" },
    { headers: ["Content-Length: 002"], body: "hi", note: "length with leading zeros" },
    { headers: ["Content-Length: 2"], body: "h", note: "length 2, one byte missing" },
    { headers: ["Content-Length: 2"], body: `hi${NEXT}`, note: "length 2, then another request" },
    { headers: ["Content-Length: 2", "Content-Length: 2"], body: "hi", note: "two equal lengths" },
    { headers: ["Content-Length: 2", "Content-Length: 3"], body: "hi!", note: "two different lengths" },
    { headers: ["Content-Length:"], body: "", note: "empty length" },
    { headers: ["Content-Length: +2"], body: "hi", note: "length with a plus" },
    { headers: ["Content-Length: 2,2"], body: "hihi", note: "length with a comma" },
  ];

  const bodiesForChunks = [
    { headers: ["Transfer-Encoding: chunked"], body: "2\r\nhi\r\n0\r\n\r\n", note: "chunked hi" },
    { headers: ["Transfer-Encoding: CHUNKED"], body: "2\r\nhi\r\n0\r\n\r\n", note: "chunked in capitals" },
    { headers: ["Transfer-Encoding: , chunked ,"], body: "0\r\n\r\n", note: "chunked with empty tokens" },
    { headers: ["Transfer-Encoding: chunked"], body: "2;a=b\r\nhi\r\n0\r\n\r\n", note: "chunk extension" },
    { headers: ["Transfer-Encoding: chunked"], body: "2\r\nhi\r\n0\r\nX-Sum: 1\r\n\r\n", note: "chunked with a trailer" },
    { headers: ["Transfer-Encoding: chunked"], body: `2\r\nhi\r\n0\r\n\r\n${NEXT}`, note: "chunked, then another request" },
    { headers: ["Transfer-Encoding: chunked"], body: "2\r\nhi", note: "chunked, body cut off" },
    { headers: ["Transfer-Encoding: chunked"], body: "2\r\nhi\r\n0\r\n", note: "chunked, last line missing" },
    { headers: ["Transfer-Encoding: chunked, chunked"], body: "0\r\n\r\n", note: "chunked twice" },
    { headers: ["Transfer-Encoding: chunked", "Transfer-Encoding: chunked"], body: "0\r\n\r\n", note: "two chunked headers" },
    { headers: ["Transfer-Encoding: gzip, chunked"], body: "0\r\n\r\n", note: "gzip then chunked" },
    { headers: ["Transfer-Encoding: chunked, gzip"], body: "0\r\n\r\n", note: "chunked then gzip" },
    { headers: ["Transfer-Encoding: gzip"], body: "0\r\n\r\n", note: "gzip only" },
    { headers: ["Transfer-Encoding:"], body: "", note: "empty transfer encoding" },
    { headers: ["Transfer-Encoding: xchunked"], body: "0\r\n\r\n", note: "token that only ends with chunked" },
    { headers: ["Content-Length: 5", "Transfer-Encoding: chunked"], body: "0\r\n\r\n", note: "length and chunked" },
    { headers: ["Content-Length: 0", "Transfer-Encoding: chunked"], body: `0\r\n\r\n${NEXT}`, note: "length 0 and chunked, then another request" },
  ];

  for (const version of ["HTTP/1.1", "HTTP/1.0"]) {
    for (const close of [false, true]) {
      for (const item of [...bodiesForLength, ...bodiesForChunks]) {
        if (version === "HTTP/1.0" && close) continue;
        const text = request({ version, headers: item.headers, body: item.body, close });
        add(`${version} close=${close} ${item.note}`, text);
      }
    }
  }

  add("GET without a body", request({ method: "GET", headers: [], body: "" }));
  add("two requests", request({ method: "GET", headers: [], body: NEXT }));
  add("HTTP/1.0 then leftover", request({ version: "HTTP/1.0", headers: [], body: NEXT }));
  return out;
}

/** Independent reading of RFC 9112 section 6.3, written from the RFC and not from RequestParser. */
function oracle(bytes) {
  const text = Buffer.from(bytes).toString("latin1");
  const messages = [];
  let at = 0;
  while (at < text.length) {
    const one = readMessage(text, at);
    if (one.kind === "wait") return format(messages, "end wait");
    if (one.kind === "err") return format(messages, `end err ${one.error}`);
    messages.push(one);
    at = one.next;
    if (!one.keepAlive) return format(messages, "end idle");
  }
  return format(messages, "end idle");
}

function format(messages, end) {
  const parts = messages.map(
    (message) =>
      `msg ${message.method} ${message.path} ${message.body.length ? hex(message.body) : "-"} ${message.keepAlive ? 1 : 0}`,
  );
  parts.push(end);
  return parts.join(" | ");
}

function readMessage(text, start) {
  let at = start;
  while (text.startsWith("\r\n", at)) at += 2;
  if (at >= text.length) return { kind: "wait" };
  const headerEnd = text.indexOf("\r\n\r\n", at);
  if (headerEnd === -1) return incompleteOrBadHead(text, at);
  const head = text.slice(at, headerEnd);
  const lines = head.split("\r\n");
  const requestLine = lines[0] ?? "";
  const parsedLine = parseRequestLine(requestLine);
  if (parsedLine.kind) return parsedLine;
  const headers = [];
  for (const line of lines.slice(1)) {
    const colon = line.indexOf(":");
    if (colon <= 0) return { kind: "err", error: "Syntax" };
    headers.push({ name: line.slice(0, colon).toLowerCase(), value: line.slice(colon + 1).trim() });
  }
  const bodyAt = headerEnd + 4;
  const framing = bodyFraming(headers, parsedLine.version);
  if (framing.kind) return framing;
  if (framing.type === "length") {
    if (text.length - bodyAt < framing.length) return { kind: "wait" };
    const body = Buffer.from(text.slice(bodyAt, bodyAt + framing.length), "latin1");
    return done(parsedLine, body, bodyAt + framing.length, headers);
  }
  const chunked = readChunked(text, bodyAt);
  if (chunked.kind) return chunked;
  return done(parsedLine, chunked.body, chunked.next, headers);
}

function incompleteOrBadHead(text, at) {
  if (text.slice(at).includes("\n") && !text.slice(at).includes("\r\n")) return { kind: "err", error: "Syntax" };
  return { kind: "wait" };
}

function parseRequestLine(line) {
  const parts = line.split(" ");
  if (parts.length !== 3) return { kind: "err", error: "Syntax" };
  const [method, target, version] = parts;
  if (!target.startsWith("/")) return { kind: "err", error: "Syntax" };
  if (version === "HTTP/1.0") return { method, path: target, version };
  if (version === "HTTP/1.1") return { method, path: target, version };
  return { kind: "err", error: "Syntax" };
}

function values(headers, name) {
  return headers.filter((header) => header.name === name).map((header) => header.value);
}

function tokens(value) {
  return value
    .split(",")
    .map((token) => token.trim())
    .filter((token) => token.length > 0);
}

function bodyFraming(headers, version) {
  const lengths = values(headers, "content-length");
  if (lengths.length > 1) return { kind: "err", error: "Syntax" };
  if (lengths.length === 1 && (lengths[0] === "" || ![...lengths[0]].every((ch) => ch >= "0" && ch <= "9"))) {
    return { kind: "err", error: "Syntax" };
  }
  const encodings = values(headers, "transfer-encoding");
  if (encodings.length > 0) {
    if (lengths.length === 1 || version === "HTTP/1.0") return { kind: "err", error: "Syntax" };
    const list = encodings.flatMap(tokens);
    const chunked = list.filter((token) => token.toLowerCase() === "chunked");
    if (chunked.length !== 1 || list[list.length - 1]?.toLowerCase() !== "chunked") {
      return { kind: "err", error: "Syntax" };
    }
    if (list.length > 1) return { kind: "err", error: "Coding" };
    return { type: "chunked" };
  }
  const length = lengths.length === 1 ? Number.parseInt(lengths[0], 10) : 0;
  return { type: "length", length };
}

function readChunked(text, start) {
  let at = start;
  const chunks = [];
  for (;;) {
    const lineEnd = text.indexOf("\r\n", at);
    if (lineEnd === -1) return { kind: "wait" };
    const line = text.slice(at, lineEnd);
    const semi = line.indexOf(";");
    const digits = semi === -1 ? line : line.slice(0, semi);
    if (digits.length === 0 || digits.length > 16 || ![...digits].every((ch) => /[0-9a-fA-F]/.test(ch))) {
      return { kind: "err", error: "Syntax" };
    }
    const size = Number.parseInt(digits, 16);
    at = lineEnd + 2;
    if (size === 0) {
      for (;;) {
        const trailerEnd = text.indexOf("\r\n", at);
        if (trailerEnd === -1) return { kind: "wait" };
        if (trailerEnd === at) {
          return { body: Buffer.concat(chunks), next: at + 2 };
        }
        const trailer = text.slice(at, trailerEnd);
        if (!trailer.includes(":")) return { kind: "err", error: "Syntax" };
        at = trailerEnd + 2;
      }
    }
    if (text.length < at + size + 2) return { kind: "wait" };
    chunks.push(Buffer.from(text.slice(at, at + size), "latin1"));
    if (text.slice(at + size, at + size + 2) !== "\r\n") return { kind: "err", error: "Syntax" };
    at += size + 2;
  }
}

function done(line, body, next, headers) {
  const connection = values(headers, "connection").flatMap(tokens);
  const close = connection.some((token) => token.toLowerCase() === "close");
  const keepAlive = line.version === "HTTP/1.1" && !close;
  return {
    kind: "msg",
    method: line.method,
    path: line.path,
    body,
    keepAlive,
    next,
  };
}

function run(command, args, input, cwd) {
  const result = spawnSync(command, args, {
    cwd,
    input,
    encoding: "utf8",
    maxBuffer: 1 << 28,
  });
  if (result.error) throw result.error;
  if (result.status !== 0) {
    throw new Error(`${command} ${args.join(" ")} failed:\n${result.stdout}${result.stderr}`);
  }
  return result.stdout;
}

function answers(stdout, count) {
  const lines = stdout.split("\n").filter((line) => line.length > 0);
  if (lines.length !== count) {
    throw new Error(`expected ${count} answers, got ${lines.length}:\n${stdout}`);
  }
  return lines;
}

const generated = cases();
const expected = generated.map((item) => oracle(item.bytes));
const input = generated
  .flatMap((item) => [`all ${hex(item.bytes)}`, `bytes ${hex(item.bytes)}`])
  .join("\n")
  .concat("\n");

run("cargo", ["build", "--quiet", "--manifest-path", rustManifest], "", root);
const rustBin = join(skill, "rust/target/debug/verify-http1-framing");
const rustOut = answers(run(rustBin, [], input, root), generated.length * 2);

const bloodDir = stageBlood();
run("blood", ["build"], "", bloodDir);
const bloodOut = answers(run("blood", ["run"], input, bloodDir), generated.length * 2);

const findings = [];
for (let i = 0; i < generated.length; i += 1) {
  const item = generated[i];
  const want = expected[i];
  for (const [edition, lines] of [
    ["Rust", rustOut],
    ["Blood", bloodOut],
  ]) {
    const all = lines[i * 2];
    const bytes = lines[i * 2 + 1];
    if (all !== want) {
      findings.push(`${edition} ${item.name}: whole buffer\n  input: ${JSON.stringify(item.bytes.toString("latin1"))}\n  oracle: ${want}\n  parser: ${all}`);
    }
    if (bytes !== all) {
      findings.push(`${edition} ${item.name}: one byte at a time differs\n  whole: ${all}\n  bytes: ${bytes}`);
    }
  }
}

if (findings.length > 0) {
  console.error(findings.join("\n\n"));
  console.error(`\n${findings.length} finding(s) in ${generated.length} connections`);
  process.exit(1);
}

console.log(`checked ${generated.length} connections, each as a whole buffer and one byte at a time, in Rust and in Blood`);
