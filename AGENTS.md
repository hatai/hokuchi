# hokuchi

A zero-dependency, Hono-like web framework with two editions: a Rust crate (`src/`) and a Blood package (`blood/`). The README status table lists what exists.

## Development flow

1. Write the feature in Rust.
2. Port it to Blood and optimize it for speed.
3. Port the improvements back to Rust.

Never delete the Blood code after step 3. It is a product of its own.

Before you call a task done, look for an open issue "CI fails on main" by `github-actions[bot]`. Checks can fail there although the pull request passed, because only a push to `main` mutates all the code. The issue "Random tests fail" reports an input that the editions answer differently. Fix these failures first. Then close the issue when `main` passes.

After each task, run a retro: read `.agents/skills/retro/SKILL.md` and follow it. The Skill tool refuses `retro` because only a person can invoke it. Turn the findings into a lint, a test, or a skill, so that the same mistake cannot happen again.

The plan up to v1.0 is in the [milestones](https://github.com/hatai/hokuchi/milestones). To add a task, follow `.github/ISSUE_TEMPLATE/task.md`, give the issue a milestone and one label (`core`, `runtime`, `client`, or `release`), and set its dependencies as "blocked by" through the API too. Its sub-issues are its steps, in order, and each one fits one pull request. Close the parent when its own "Done when" holds. Run `mise run plan:check` after you change issues.

## Invariants

- **No dependencies.** Rust uses `std` only. Blood uses `std` only, so do not `blood pkg add` official packages such as `http`. `scripts/check-zero-deps.sh` enforces both.
- **`unsafe` only in `crates/hokuchi-runtime`.** Every other crate forbids it. `scripts/check-unsafe.sh` enforces this. The runtime needs no Blood port, because the `std` of Blood has one.
- **Same behavior in both editions.** Give both the same type names and behavior. Put test cases in `cases/*.tsv`, which the tests of both editions read. If a client can choose the input, also write random cases, as "Run the random tests" in `CONTRIBUTING.md` describes. `scripts/check-editions.mjs` compares the names of types and constants, and the use of the cases. Idioms may differ, such as `Result` in Rust and `fails` in Blood. If `std` of Blood has the type already, use it and list it in that script.
- **Few Blood capabilities.** `blood/package.blood` lists them, and only `server.blood`, `log.blood` and `test_client.blood` may use them. Keep parsing and routing pure. Code that needs another capability gets a package of its own, such as `blood-signals/`, because Blood asks every user of a package to allow all that its code can use.
- **Honest claims.** Do not document a feature before it works. Do not claim a speedup without a benchmark.
- **References are for design.** Read Hono for the API, Tokio for the runtime, and [blood-web](https://github.com/anomalyco/blood-web) for Blood web code. If you copy code, keep its license notice.

## Commands

`mise.toml` defines every command. The hooks (`hk.pkl`) and CI call the same tasks.

- `mise bootstrap` installs the tools and the Git hooks, and Clang on Linux. To add a step to the setup of a machine, add it to `[bootstrap]` or the `bootstrap` task in `mise.toml`.
- `mise run check` runs everything. Run it before you finish.
- If a cloud container has no `mise`, run `sh scripts/setup-cloud.sh` first. It takes about a minute. `lint:actions-lock` fails there with a 403, because the container can read only this repository through the GitHub API. That failure cancels the other tasks, so run `MUTANTS_SINCE=origin/main mise run --continue-on-error check` there. It mutates only the lines that differ from `main`. Accept only that one failure.
- `mise run test:rust` and `mise run test:blood` run the tests of one edition.
- `mise run bench` compares the speed of both editions. Give a benchmark the same name in `benches/hokuchi.rs` and `blood/bench_tests.blood`. After you change code that runs for each request, run `BENCH_BASE=origin/main mise run bench` to compare it with `main`. `mise run test:speed` fails if a benchmark needs many more instructions than on `main`, and "Keep the speed" in `CONTRIBUTING.md` says how to accept that.
- Pushing a `v*` tag publishes both editions, also to crates.io, and nobody can undo that. Do it only when a person asks for that release, as "Release a version" in `CONTRIBUTING.md` describes.
- `mise run lint:blood` also prints advice without failing. Fix the advice too.
- `test:rust` and `test:blood` also run mutation tests, and `test:rust` needs 95% coverage. Add a test for each surviving mutant. If no test can catch it, accept it as CONTRIBUTING.md describes.
- A pull request mutates only the lines it changes, and a push to `main` mutates everything. `mise run mutants:changed` does the first locally.
- After you change a `uses:` line, run `gh-actions-lock`. Never edit `.github/workflows/actions.lock` by hand. A cloud container cannot run it, so merge `main`, push the change without the lock file, and use `git apply` with the diff that the failed `lint:actions-lock` prints in CI. The diff must touch only the actions that you changed. If another commit differs, its tag has moved, so stop and tell the person.
- The `post-commit` hook starts a review by Claude Haiku with roborev. Run `mise exec -- roborev job wait` to read it, and fix the findings that are right.
- In a cloud container, `scripts/setup-cloud.sh` installs that hook only if `ROBOREV_CLAUDE_CODE_OAUTH_TOKEN` is set. If `.git/hooks/post-commit` does not exist there, start a subagent with the model `haiku` after each commit. Tell it to read `REVIEW.md`, to review the commit by its hash, and to change nothing. Fix the findings that are right before you push.

Blood is pre-alpha and changes often. Read `.agents/skills/blood/SKILL.md` before you write Blood.

## Review guidelines

When you review a commit or a pull request, read `REVIEW.md` first and apply all of it. For a security review, or a change to parsing, `unsafe` code, or CI, also apply the security review guidelines in `SECURITY.md`. Add new rules to the file that fits, not here. For a pull request, read "commit" in `REVIEW.md` as the whole diff against `main`. Check the invariants above too. For each finding, give the file, the line, and the input, the state, or the rule that shows the problem. If you find nothing, say so.

## Documents

- English is the source. Update the Japanese version in the same change: `X.md` and `X.ja.md` at the root, `docs/content/` and `docs/content/ja/` for the site. `AGENTS.md` and `REVIEW.md` are for agents and have no Japanese version.
- Put a new changelog entry, list item, `mod` line or benchmark beside a related one in the middle of its list. Parallel pull requests that add to the end conflict, and each conflict restarts a CI run of about 40 minutes.
- Commit messages follow Conventional Commits. The subject can be in Japanese.
- `.agents/skills/` and `.claude/skills/` hold third-party skills. Do not edit them.
