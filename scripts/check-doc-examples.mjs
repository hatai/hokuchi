// Fails when a Rust or Blood example in docs/content/ does not compile, when one that starts no server fails,
// or when the examples of a page differ between English and Japanese.
import { spawnSync } from "node:child_process";
import { cpSync, globSync, mkdirSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";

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

const errors = [];

// A Git hook sets variables such as GIT_DIR, which would make Git work on this repository instead of the one below.
const env = {
  ...Object.fromEntries(Object.entries(process.env).filter(([name]) => !name.startsWith("GIT_"))),
  // The other packages install hokuchi too, which Blood otherwise refuses for a repository on this machine.
  BLOOD_PKG_ALLOW_LOCAL: "1",
};

/** Runs a command in `cwd`, records its output if it fails, and returns its standard output. */
function run(what, cwd, command, ...args) {
  const { status, stdout, stderr, error } = spawnSync(command, args, { cwd, env, encoding: "utf8", timeout: 60_000 });
  if (status !== 0) errors.push(`${what}\n${error ?? ""}${stdout ?? ""}${stderr ?? ""}`);
  return stdout ?? "";
}

// Each Blood example is a package of its own that installs hokuchi from a Git repository, as the guide says.
// Blood limits the capabilities only of such an external package, not of a member of the same workspace.
const packages = "target/doc-examples-blood";
rmSync(packages, { recursive: true, force: true });
const repository = `${process.cwd()}/${packages}/hokuchi`;
const members = ["blood", "blood-files", "blood-remote", "blood-signals", "blood-unix"];
for (const member of members) {
  cpSync(member, `${repository}/${member}`, { recursive: true, filter: (path) => !path.endsWith("_tests.blood") });
}
// The other packages find the first one through the workspace.
writeFileSync(`${repository}/workspace.blood`, `Workspace {\n    members: ${JSON.stringify(members)}\n}\n`);
const git = (...args) => run("cannot make a Git repository of the Blood package", repository, "git", ...args).trim();
git("init", "--quiet");
git("add", ".");
git("-c", "user.name=check", "-c", "user.email=check@localhost", "-c", "commit.gpgsign=false", "commit", "--quiet", "--message=check");
const revision = git("rev-parse", "HEAD");
const [, add] = readFileSync("docs/content/getting-started.mdx", "utf8").match(/^blood (pkg add .+)$/m) ?? [];
if (add === undefined) throw new Error("getting-started.mdx has no `blood pkg add` command");
const install = add
  .replace(/https:\S+/, `file://${repository}`)
  .replace(/--(branch|tag)=\S+/, `--rev=${revision}`)
  .split(" ");
// server.mdx describes these changes of the command.
const installOther = (name, permission) => [
  ...install.map((part) => (part.startsWith("--path=") ? `--path=blood-${name}` : part.replace(/^--name=hokuchi$/, `--name=hokuchi_${name}`))),
  permission,
];
const others = { files: installOther("files", "--caps=Fs"), remote: installOther("remote", "--allow-ffi"), signals: installOther("signals", "--caps=Process"), unix: installOther("unix", "--caps=Fs") };
// Packages of Blood itself that an example can use, with the capabilities that they need.
const official = { bsqlite: ["--caps=Clock,Fs,Stdio"], log: ["--caps=Clock,Env,Fs,Stdio"], md: [] };

// An example that needs another crate has the language `rs`. It must be a part of a program in integrations/,
// because `test:integrations` compiles those.
const indent = (text) => text.replace(/^ +/gm, "");
const integrations = globSync("integrations/*/src/*.rs").map((file) => indent(readFileSync(file, "utf8")));

const counts = { rust: 0, blood: 0 };
// An invalid pattern compiles, but fails when the app is built.
const programs = [];
// A server runs until someone stops it. The name of the middleware `server_timing` is another word.
const serves = (code) => /\b(serve|serve_with_calls|Server|bind)\b/.test(code);
for (const page of readdirSync("docs/content", { recursive: true })) {
  if (!page.endsWith(".mdx") || page.startsWith("ja/")) continue;
  for (const language of [...Object.keys(counts), "rs"]) {
    if (examples(page, language).join("\n") !== examples(`ja/${page}`, language).join("\n")) {
      errors.push(`${page}: the ${language} examples differ from ja/${page}`);
    }
  }
  const name = page.replace(/\.mdx$/, "").replaceAll("/", "-");
  for (const code of examples(page, "rs")) {
    if (!integrations.some((program) => program.includes(indent(code)))) errors.push(`${page}: no program in integrations/ has this example:\n${code}`);
  }
  for (const code of examples(page, "rust")) {
    counts.rust += 1;
    const program = `${name}-${counts.rust}`;
    if (!serves(code)) programs.push({ page, program });
    writeFileSync(
      `${crate}/src/bin/${program}.rs`,
      // An example with a `main` is a whole program.
      code.includes("fn main()") ? code : `fn main() -> Result<(), Box<dyn std::error::Error>> {\n${code}\nOk(())\n}\n`,
    );
  }
  for (const code of examples(page, "blood")) {
    counts.blood += 1;
    const directory = `${packages}/${name}-${counts.blood}`;
    mkdirSync(directory);
    writeFileSync(`${directory}/package.blood`, `Package {\n    name: "example"\n}\n`);
    writeFileSync(`${directory}/example.blood`, code);
    run(`${page}: cannot install hokuchi`, directory, "blood", ...install);
    for (const [other, command] of Object.entries(others)) {
      if (code.includes(`hokuchi_${other}.`)) run(`${page}: cannot install hokuchi_${other}`, directory, "blood", ...command);
    }
    for (const [other, options] of Object.entries(official)) {
      if (new RegExp(`(?<![\\w.])${other}\\.\\w`).test(code)) {
        run(`${page}: cannot install ${other}`, directory, "blood", "pkg", "add", other, ...options);
      }
    }
    run(`${page}: a Blood example does not compile`, directory, "blood", "check");
    const [namespaceLine = ""] = code.match(/^namespace [\w.]+/m) ?? [];
    const apps = [...code.matchAll(/^(?:pub )?fn (\w+)\(\) -> hokuchi\.App\b.*$/gm)];
    const tests = apps.map(([line, app]) => `test "build ${app}" { let _app = ${app}()${line.includes(" fails ") ? "?" : ""} }\n`);
    if (!serves(code) && /^pub fn main\(\)/m.test(code)) {
      tests.push(`test "run main" { main()${/^pub fn main\(\) fails /m.test(code) ? "?" : ""} }\n`);
    }
    if (tests.length > 0) writeFileSync(`${directory}/apps_tests.blood`, `${namespaceLine}\n\n${tests.join("\n")}`);
    if (tests.length > 0 || /^test "/m.test(code)) run(`${page}: a Blood example fails`, directory, "blood", "test");
  }
}
for (const [language, count] of Object.entries(counts)) {
  if (count === 0) errors.push(`found no ${language} example, so this check no longer works`);
}

// The end of an example can use a variable that the reader would use.
const errorsBefore = errors.length;
env.RUSTFLAGS = "-D warnings -A unused-variables";
run("a Rust example does not compile", ".", "cargo", "build", "--quiet", "--offline", "--manifest-path", `${crate}/Cargo.toml`, "--target-dir", `${crate}/target`);
if (errors.length === errorsBefore) {
  // An example can write a file, which must not end up in this repository.
  for (const { page, program } of programs) run(`${page}: the Rust example ${program} fails`, crate, `./target/debug/${program}`);
}
if (programs.length === 0) errors.push("found no Rust example to run, so this check no longer works");

if (errors.length > 0) {
  console.error(errors.join("\n"));
  process.exit(1);
}
console.log(`${counts.rust} Rust and ${counts.blood} Blood examples compile, and ${programs.length} Rust examples run`);
