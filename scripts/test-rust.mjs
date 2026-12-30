// Runs the Rust tests with coverage and adds the source files to target/nextest/default/junit.xml.
// Usage: node scripts/test-rust.mjs
// Trunk Flaky Tests identifies a test by its file too, and nextest does not write it. This also
// runs after a failure, because a failed test without its file would look like another test.
import { execFileSync, spawnSync } from "node:child_process";
import { existsSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { relative } from "node:path";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("..", import.meta.url));
const reportFile = `${root}/target/nextest/default/junit.xml`;

// A report from an earlier run must not be uploaded as the result of this one.
rmSync(reportFile, { force: true });

// Test binaries of code that has since changed or been renamed stay here, and their code counts as not
// covered. "cargo llvm-cov clean --workspace" keeps those of a renamed crate.
rmSync(`${root}/target/llvm-cov-target`, { recursive: true, force: true });

const coverage = ["--fail-under-lines", "95", "--fail-under-regions", "95"];
const { status, error } = spawnSync("cargo", ["llvm-cov", "nextest", "--workspace", "--locked", ...coverage], {
  cwd: root,
  // Without llvm-tools, cargo-llvm-cov asks on stdin and waits forever. It installs them if stdin is empty.
  stdio: ["ignore", "inherit", "inherit"],
});
if (error) throw error;

if (existsSync(reportFile)) {
  const metadata = JSON.parse(
    execFileSync("cargo", ["metadata", "--no-deps", "--format-version", "1", "--locked"], {
      cwd: root,
      encoding: "utf8",
      maxBuffer: 64 * 1024 * 1024,
    }),
  );
  // nextest uses its binary ID as the class name: https://nexte.st/docs/glossary/#binary-id
  const files = new Map();
  for (const { name: crate, targets } of metadata.packages) {
    for (const { kind, name, src_path } of targets) {
      const file = relative(metadata.workspace_root, src_path);
      if (kind[0] === "test") files.set(`${crate}::${name}`, file);
      else if (["bin", "example", "bench"].includes(kind[0])) files.set(`${crate}::${kind[0]}/${name}`, file);
      else if (kind[0] !== "custom-build") files.set(crate, file);
    }
  }
  const xml = readFileSync(reportFile, "utf8").replace(
    /<testcase name="[^"]*" classname="([^"]*)"/g,
    (tag, binary) => {
      if (!files.has(binary)) throw new Error(`no source file for the test binary ${binary}`);
      return `${tag} file="${files.get(binary)}"`;
    },
  );
  writeFileSync(reportFile, xml);
}

process.exit(status ?? 1);
