// Fails when a Rust example in docs/content/ does not compile, or when the examples of a page differ
// between English and Japanese.
import { spawnSync } from "node:child_process";
import { mkdirSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";

process.chdir(new URL("..", import.meta.url).pathname);

const examples = (page) =>
  [...readFileSync(`docs/content/${page}`, "utf8").matchAll(/^```rust.*\n([^]*?)^```$/gm)].map((match) => match[1]);

const crate = "target/doc-examples";
rmSync(`${crate}/src`, { recursive: true, force: true });
mkdirSync(`${crate}/src/bin`, { recursive: true });
writeFileSync(
  `${crate}/Cargo.toml`,
  `[package]
name = "doc-examples"
edition = "2024"

[dependencies]
raden = { path = "../.." }
raden-runtime = { path = "../../crates/raden-runtime" }

[lints.cargo]
unused_dependencies = "allow"

[workspace]
`,
);

const errors = [];
let count = 0;
for (const page of readdirSync("docs/content", { recursive: true })) {
  if (!page.endsWith(".mdx") || page.startsWith("ja/")) continue;
  const codes = examples(page);
  if (codes.join("\n") !== examples(`ja/${page}`).join("\n")) {
    errors.push(`${page}: the Rust examples differ from ja/${page}`);
  }
  for (const [index, code] of codes.entries()) {
    const name = `${page.replace(/\.mdx$/, "").replaceAll("/", "-")}-${index + 1}`;
    writeFileSync(
      `${crate}/src/bin/${name}.rs`,
      `fn main() -> Result<(), Box<dyn std::error::Error>> {\n${code}\nOk(())\n}\n`,
    );
    count += 1;
  }
}
if (count === 0) errors.push("found no Rust example, so this check no longer works");

if (errors.length > 0) {
  console.error(errors.join("\n"));
  process.exit(1);
}
const { status } = spawnSync("cargo", ["check", "--quiet", "--offline", "--manifest-path", `${crate}/Cargo.toml`], {
  // The end of an example can use a variable that the reader would use.
  env: { ...process.env, RUSTFLAGS: "-D warnings -A unused-variables" },
  stdio: "inherit",
});
if (status !== 0) process.exit(1);
console.log(`${count} examples compile`);
