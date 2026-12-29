// Fails when a file names a mise task that mise.toml does not define.
import { execFileSync } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";

process.chdir(new URL("..", import.meta.url).pathname);

const run = (command, ...args) => execFileSync(command, args, { encoding: "utf8" });
const tasks = new Set(JSON.parse(run("mise", "tasks", "ls", "--json")).map((task) => task.name));
const files = run("git", "ls-files", "-z", "--cached", "--others", "--exclude-standard", "--", ".", ":!.agents", ":!.claude")
  .split("\0")
  .filter((file) => /\.(md|mdx|mjs|pkl|sh|yml|toml)$/.test(file) && existsSync(file));

const errors = files.flatMap((file) =>
  readFileSync(file, "utf8")
    .split("\n")
    .flatMap((line, index) =>
      [...line.matchAll(/\bmise run ([a-z][\w:-]*)/g)]
        .filter(([, task]) => !tasks.has(task))
        .map(([, task]) => `${file}:${index + 1}: no mise task "${task}"`),
    ),
);

if (errors.length > 0) {
  console.error(errors.join("\n"));
  process.exit(1);
}
