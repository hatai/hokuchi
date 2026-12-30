// Publishes the crates in target/release-files to crates.io: node scripts/release-publish.mjs [--dry-run]
// A crate that crates.io already has is left alone, so a release that failed halfway can run again.
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { readFileSync, readdirSync } from "node:fs";
import { setTimeout as sleep } from "node:timers/promises";

process.chdir(new URL("..", import.meta.url).pathname);

const FILES = "target/release-files";
const INDEX = process.env.CRATES_INDEX ?? "https://index.crates.io";
// hokuchi needs hokuchi-runtime on crates.io first.
const NAMES = ["hokuchi-runtime", "hokuchi"];

const cargo = (...args) => execFileSync("cargo", args, { stdio: "inherit", env: { ...process.env, CARGO_TARGET_DIR: "target" } });
const checksumOf = (file) => createHash("sha256").update(readFileSync(file)).digest("hex");

/** Returns the checksum that crates.io has for a version, or undefined if it does not have the version. */
async function publishedChecksum(name, version) {
  const response = await fetch(`${INDEX}/${name.slice(0, 2)}/${name.slice(2, 4)}/${name}`, { cache: "no-store" });
  if (response.status === 404) return undefined;
  if (!response.ok) throw new Error(`the index of crates.io answered ${response.status} for ${name}`);
  const lines = (await response.text()).split("\n").filter(Boolean);
  return lines.map((line) => JSON.parse(line)).find((entry) => entry.vers === version)?.cksum;
}

const crates = NAMES.map((name) => {
  const file = readdirSync(FILES).find((file) => file.startsWith(`${name}-`) && /^\d.*\.crate$/.test(file.slice(name.length + 1)));
  if (!file) throw new Error(`${FILES} has no crate of ${name}`);
  return { name, file, version: file.slice(name.length + 1, -".crate".length), checksum: checksumOf(`${FILES}/${file}`) };
});

// Cargo packs the crates again when it publishes them. The attestation is only for the bytes in FILES,
// and nobody can replace a published version, so look for a difference before the first upload.
cargo("package", "--quiet", "--workspace", "--locked", "--no-verify");
for (const { file, checksum } of crates) {
  if (checksumOf(`target/package/${file}`) !== checksum) throw new Error(`Cargo packs other bytes than ${FILES}/${file}`);
}

if (process.argv.includes("--dry-run")) {
  cargo("publish", "--workspace", "--locked", "--dry-run");
  process.exit();
}

const missing = [];
for (const crate of crates) {
  const published = await publishedChecksum(crate.name, crate.version);
  if (published === undefined) missing.push(crate);
  else if (published === crate.checksum) console.log(`crates.io already has ${crate.name} ${crate.version}`);
  else throw new Error(`crates.io already has other bytes for ${crate.name} ${crate.version}`);
}

for (const { name, version, checksum } of missing) {
  cargo("publish", "--package", name, "--locked", "--no-verify");
  // Cargo waits for the index, but only for a minute.
  let published;
  for (let tries = 0; tries < 20 && !(published = await publishedChecksum(name, version)); tries++) await sleep(3000);
  if (published !== checksum) throw new Error(`crates.io has the checksum ${published} for ${name} ${version}, not ${checksum}`);
}
