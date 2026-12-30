// Puts another commit of this repository in a folder, so that a benchmark can compare with it.
import { execFileSync } from "node:child_process";
import { existsSync, rmSync } from "node:fs";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("..", import.meta.url));
const git = (args, cwd = root) => execFileSync("git", args, { cwd, encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] }).trim();

/** Checks out a commit, such as `origin/main`, in target/bench-base and returns the folder. */
export function checkOutBase(base) {
  const folder = `${root}target/bench-base`;
  const commit = git(["rev-parse", "--verify", `${base}^{commit}`]);
  if (existsSync(`${folder}/.git`)) {
    git(["checkout", "--detach", commit], folder);
  } else {
    // Without its own .git, a command in the folder would change this checkout.
    rmSync(folder, { recursive: true, force: true });
    git(["worktree", "add", "--force", "--detach", folder, commit]);
  }
  return folder;
}
