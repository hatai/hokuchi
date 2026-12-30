// Fails when a Rust or Blood example in docs/content/ does not compile, or when the examples of a page
// differ between English and Japanese.
import { spawnSync } from "node:child_process";
import { cpSync, mkdirSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";

process.chdir(new URL("..", import.meta.url).pathname);

const examples = (page, language) =>
  [...readFileSync(`docs/content/${page}`, "utf8").matchAll(/^```(\w+).*\n([^]*?)^```$/gm)]
    .filter((match) => match[1] === language)
    .map((match) => match[2]);

const crate = "target/doc-examples";
rmSync(`${crate}/src`, { recursive: true, force: true });
mkdirSync(`${crate}/src/bin`, { recursive: true });
writeFileSync(
  `${crate}/Cargo.toml`,
  `[package]
name = "doc-examples"
edition = "2024"

[dependencies]
hokuchi = { path = "../.." }
hokuchi-runtime = { path = "../../crates/hokuchi-runtime" }

[lints.cargo]
unused_dependencies = "allow"

[workspace]
`,
);

// Each Blood example is a package in a workspace of its own, so that their names cannot collide.
const workspaces = "target/doc-examples-blood";
rmSync(workspaces, { recursive: true, force: true });

const errors = [];
const counts = { rust: 0, blood: 0 };
for (const page of readdirSync("docs/content", { recursive: true })) {
  if (!page.endsWith(".mdx") || page.startsWith("ja/")) continue;
  for (const language of Object.keys(counts)) {
    if (examples(page, language).join("\n") !== examples(`ja/${page}`, language).join("\n")) {
      errors.push(`${page}: the ${language} examples differ from ja/${page}`);
    }
  }
  const name = page.replace(/\.mdx$/, "").replaceAll("/", "-");
  for (const code of examples(page, "rust")) {
    counts.rust += 1;
    writeFileSync(
      `${crate}/src/bin/${name}-${counts.rust}.rs`,
      // An example with a `main` is a whole program.
      code.includes("fn main()") ? code : `fn main() -> Result<(), Box<dyn std::error::Error>> {\n${code}\nOk(())\n}\n`,
    );
  }
  for (const code of examples(page, "blood")) {
    counts.blood += 1;
    const workspace = `${workspaces}/${name}-${counts.blood}`;
    mkdirSync(`${workspace}/example`, { recursive: true });
    cpSync("blood", `${workspace}/hokuchi`, { recursive: true, filter: (path) => !path.endsWith("_tests.blood") });
    writeFileSync(`${workspace}/workspace.blood`, `Workspace { members: ["example", "hokuchi"] }\n`);
    writeFileSync(
      `${workspace}/example/package.blood`,
      `Package {
    name: "example"
    deps: [Dep { name: "hokuchi", caps: [.Clock, .Net] }]
}
`,
    );
    writeFileSync(`${workspace}/example/example.blood`, code);
    const { status, stdout, stderr } = spawnSync("blood", ["check"], { cwd: workspace, encoding: "utf8" });
    if (status !== 0) errors.push(`${page}: a Blood example does not compile\n${stdout}${stderr}`);
  }
}
for (const [language, count] of Object.entries(counts)) {
  if (count === 0) errors.push(`found no ${language} example, so this check no longer works`);
}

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
console.log(`${counts.rust} Rust and ${counts.blood} Blood examples compile`);
