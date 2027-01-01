// Fails when the Rust and the Blood edition differ in their public types or constants,
// or when only one of them reads a file in cases/.
import { readFileSync, readdirSync } from "node:fs";

process.chdir(new URL("..", import.meta.url).pathname);

const read = (dir, matches) =>
  readdirSync(dir, { recursive: true }).filter(matches).map((file) => readFileSync(`${dir}/${file}`, "utf8")).join("\n");
const find = (source, pattern) => new Set([...source.matchAll(pattern)].map((match) => match[1]));

const isTest = (file) => file.endsWith("_tests.blood");
const rust = read("src", (file) => file.endsWith(".rs"));
const blood = read("blood", (file) => file.endsWith(".blood") && !isTest(file));

// Some packages beside `blood/` have code that needs another capability.
const bloodTests = readdirSync(".").filter((folder) => /^blood(-|$)/.test(folder)).map((folder) => read(folder, isTest)).join("\n");

const comparisons = [
  ["public type", find(rust, /^pub (?:struct|enum|trait) (\w+)/gm), find(blood, /^pub (?:struct|enum|trait|layer) (\w+)/gm)],
  ["public constant", find(rust, /^\s*pub const ([A-Z]\w*):/gm), find(blood, /^pub const (?:\w+\.)?([A-Z]\w*):/gm)],
  ["use of cases/", find(read("tests", (file) => file.endsWith(".rs")), /cases\/(\w+\.tsv)"/g), find(bloodTests, /cases\/(\w+\.tsv)"/g)],
];

// Types of std that Blood uses instead of a type of its own. The shared cases check that they behave
// like the ones in Rust.
const inBloodStd = {
  Base64: "std.enc.Base64",
  FromJson: "std.Json",
  HmacSha256: "std.crypto.HmacSha256",
  HmacSha384: "std.crypto.HmacSha384",
  HmacSha512: "std.crypto.HmacSha512",
  InvalidBase64: "std.Malformed",
  InvalidJson: "std.json.Bad",
  Json: "std.json.Value",
  JsonNumber: "std.json.Number",
  JsonReader: "std.json.Pull",
  LogBridge: "std.Log",
  LogLevel: "std.log.Level",
  LogOutput: "std.Log",
  LogRecord: "std.Log",
  LogValue: "std.log.Field",
  Sha1: "std.crypto.Sha1",
  Sha256: "std.crypto.Sha256",
  Sha384: "std.crypto.Sha384",
  Sha512: "std.crypto.Sha512",
  ToJson: "std.Json",
};
for (const [name, type] of Object.entries(inBloodStd)) {
  if (comparisons[0][2].has(name)) throw new Error(`Blood has ${name}, so remove ${type} from this script`);
  comparisons[0][2].add(name);
}

// Types that only Rust needs, and why.
const onlyInRust = {
  LogHandle: "a middleware gives its context away with `Next::run`, but keeps it in Blood",
};
for (const name of Object.keys(onlyInRust)) {
  if (!comparisons[0][1].delete(name)) throw new Error(`Rust has no ${name}, so remove it from this script`);
}

// Types that the runtime of Rust has, and that Blood has a port of.
const runtime = read("crates/hokuchi-runtime/src", (file) => file.endsWith(".rs"));
for (const name of ["Broadcast", "BroadcastReceiver", "Missed"]) {
  if (new RegExp(`^pub (?:struct|enum) ${name}\\b`, "m").test(runtime)) comparisons[0][1].add(name);
}

// Types that only Blood needs. A server there gets its files and the addresses of its clients from layers, and a
// handler cannot call a database itself, so `Calls` gives its values to the program.
for (const name of ["Calls", "Defaults", "FileInfo", "FileQuery", "NoAddresses", "NoFiles"]) {
  if (!comparisons[0][2].delete(name)) throw new Error(`Blood has no ${name}, so remove it from this script`);
}

const errors = [];
for (const [kind, inRust, inBlood] of comparisons) {
  if (inRust.size === 0) errors.push(`found no ${kind} in Rust, so this check no longer works`);
  for (const name of inRust.difference(inBlood)) errors.push(`${kind} ${name}: missing in Blood`);
  for (const name of inBlood.difference(inRust)) errors.push(`${kind} ${name}: missing in Rust`);
}
const [, inRust] = comparisons.at(-1);
for (const file of readdirSync("cases")) if (!inRust.has(file)) errors.push(`cases/${file}: no test reads it`);

if (errors.length > 0) {
  console.error(errors.join("\n"));
  process.exit(1);
}
