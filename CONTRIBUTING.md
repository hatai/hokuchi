# Contributing to hokuchi

[日本語](CONTRIBUTING.ja.md)

You can write issues and pull requests in English or Japanese. The [code of conduct](CODE_OF_CONDUCT.md) applies to every contribution. Report vulnerabilities as [SECURITY.md](SECURITY.md) describes, not in an issue.

## Set up your machine

Install [mise](https://mise.jdx.dev), then run this command in the repository:

```sh
mise bootstrap
```

It does these steps, and you can run it again at any time:

1. On Linux, it installs the packages `clang` and `valgrind` of your distribution if they are missing. Valgrind counts the instructions of the benchmarks. Blood needs Clang 16 or newer, so install a newer one yourself if your distribution has an older one. On macOS, Clang comes with the Xcode Command Line Tools. On Windows, install Clang yourself.
2. It installs every other tool at the version in `mise.lock`.
3. It installs the Git hooks that `hk.pkl` defines.

If your global mise config has a `[bootstrap]` section, the command applies that too. `mise bootstrap --dry-run` shows every change first.

These are the Git hooks:

| Hook | What it does |
| --- | --- |
| `pre-commit` | Formats the staged files, then runs the linters |
| `commit-msg` | Checks that the message follows [Conventional Commits](https://www.conventionalcommits.org) |
| `post-commit` | Starts a review of the commit in the background, with [roborev](https://roborev.io) |
| `pre-push` | Runs `test:rust` and `test:blood`, with the mutation tests only for the lines that differ from `main` |

### Read the reviews of your commits

roborev reviews each commit with Claude Haiku. It runs [Claude Code](https://code.claude.com/docs) on your machine with your account, so install `claude` and sign in first. Without it, commits still work, but their reviews fail.

| Command | What it does |
| --- | --- |
| `mise exec -- roborev job wait` | Waits for the review of the last commit and prints it |
| `mise exec -- roborev job list --open` | Lists the reviews that nobody has closed |
| `mise exec -- roborev tui` | Opens all reviews in the terminal |
| `mise exec -- roborev job close ID` | Closes a review after you fix its findings or decide against them |

`.roborev.toml` sets the model, and `REVIEW.md` holds the rules for the reviewer. roborev reads `REVIEW.md` from `main`, so a change to it applies after the merge. If you installed the hooks before `post-commit` existed, run `mise bootstrap` again.

## Run the checks

`mise run check` runs everything that CI runs. You can also run one task:

| Task | What it checks |
| --- | --- |
| `mise run lint:workflows` | The GitHub Actions workflows, with arbitre |
| `mise run lint:actions-lock` | That `.github/workflows/actions.lock` matches the workflows and GitHub |
| `mise run lint:skills` | That the agent skills, their symlinks, and `skills-lock.json` match |
| `mise run lint:tasks` | That the files name only mise tasks that exist, and that `mise bootstrap --dry-run` works |
| `mise run lint:editions` | That both editions have the same public names and read the same test cases |
| `mise run lint:closes` | That no test of the Blood edition reads the number of closes after a wait for the client, because that wait can close a poller, which counts |
| `mise run lint:doc-examples` | That the examples of the documentation compile, that those without a server run, and that they are the same in English and Japanese |
| `mise run lint:links` | That the links between the Markdown files, also the pages of the site, lead to files and headings that exist |
| `mise run lint:conflicts` | That no file has the markers of an unresolved merge conflict |
| `mise run lint:words` | That the Japanese documents spell each of a few words in one way |
| `mise run lint:release` | That both editions have the same version, that both changelogs list the same versions and dates, that the guides name each new feature of the changelogs, and the tests of the scripts for a release |
| `mise run lint:rust` | Clippy, that hokuchi has no dependencies, and that only `hokuchi-runtime` can use `unsafe` |
| `mise run lint:blood` | `blood check` and `blood lint` |
| `mise run format:rust` | rustfmt |
| `mise run format:blood` | Trailing whitespace and final newlines in the Blood files and the test cases, because Blood has no formatter yet |
| `mise run test:rust` | The tests with cargo-nextest, at least 95% coverage, the doctests, the tests again in a release build, and the mutation tests |
| `mise run test:blood` | The Blood tests on the native engine, that none of them takes over 8 seconds, and the mutation tests |
| `mise run test:speed` | That no benchmark needs many more instructions than on `main`, in both editions. It needs Linux and is skipped elsewhere |
| `mise run test:examples` | That the apps in `examples/` build, and that both editions give the answers in their `cases.tsv`. They use port 3000 |
| `mise run test:integrations` | That the programs in `integrations/` build with other libraries, give the answers in their `cases.tsv`, and write the lines in their `log.txt`, if they have one. `mise run test:integrations log` checks only the one in `integrations/log`. They use port 3000 |
| `mise run test:fuzz` | That both editions give the same answer to random requests, URLs, routes, headers, JSON texts and forms |
| `mise run docs:build` | The links and the build of the documentation site |

`lint:actions-lock` calls the GitHub API, so sign in with `gh auth login` first. After you change a `uses:` line in a workflow, run `gh-actions-lock` and commit the lock file. It pins every action to a commit, so write the full version tag in the workflow.

`mise run bench` compares the speed of the two editions. It is not part of `mise run check`, because its result depends on the machine. `mise run bench 5 cookie` runs only the benchmarks with `cookie` in their name, five times. `BENCH_BASE=origin/main mise run bench` compares each edition with `main` instead, to find what a change made slower. Another layout of the program alone can move a result by about 10%, so also run it with a filter before you trust a small difference.

`mise run bench:count` counts the instructions of each benchmark in both editions, with [Valgrind](https://valgrind.org). It works only on Linux. The time of a benchmark changes from run to run, but the count of the same program stays the same. A count does not show everything: two programs with the same count can take a different time, for example when one of them waits for memory more often. `mise run bench:count 5 cookie` counts only the benchmarks with `cookie` in their name, five times.

`mise run bench:load` starts the server of each edition, and sends requests over 64 connections. It reports the requests per second and the time for an answer. On Linux, the server and the client get CPUs of their own, so close other programs first. `mise run bench:load 3 10` does three runs of ten seconds for each server. `BENCH_BASE=v0.1.1 mise run bench:load` also measures the servers of that version.

`test:rust` and `test:blood` also write JUnit reports to `target/`. CI uploads them to [Trunk Flaky Tests](https://docs.trunk.io/flaky-tests/overview), which finds tests that pass and fail on the same code.

`mise run macos:rust` runs the Rust tests on macOS in a debug and a release build, Clippy, and the mutation tests of the code that only macOS compiles. CI runs it on macOS for each push to `main`, and for a pull request that touches the Rust code, its test cases, or its tools. GitHub cancels the job when it has no free macOS machine for 15 minutes. Then run the job again.

`mise run windows:rust` does the same on Windows, and `mise run windows:blood` runs the Blood tests there. Both also run the apps in `examples/` and send them Ctrl+C and Ctrl+Break. CI runs both for each pull request, and `check-pass` requires them. On another system, you can at least compile and lint the code for Windows: `rustup target add x86_64-pc-windows-gnu`, then `cargo clippy --workspace --all-targets --locked --target x86_64-pc-windows-gnu -- -D warnings`.

`mise run plan:check` checks that the issues of the milestones agree with each other. It is not part of `mise run check`, because it reads GitHub and not your change.

[Trunk Dynamic CI](https://docs.trunk.io/dynamic-ci) can skip checks that a pull request does not need. The merge queue still runs all of them. A skipped check reports no status, so the ruleset of `main` requires `check-pass`, which passes only if every task of the `check` job passed or Trunk skipped it. A new task in the matrix of `check` is therefore required without a change to the ruleset.

When you make a new check required in the ruleset of `main`, update the branch of every open pull request with the **Update branch** button. A branch from before the check never runs it, so its pull request stays blocked although every check it shows is green. Do not set `rebaseWhen` to `behind-base-branch` in `renovate.json` to avoid this. A rebase sends a pull request that is in the merge queue [back to waiting for its checks](https://docs.trunk.io/merge-queue/concepts-and-optimizations/common-problems).

To preview the documentation site, run `mise run docs:dev`. A push to `main` publishes the site only if `CHANGELOG.md` has no version that is "not released yet", because the guides install the last release. The changes since then appear with the next release.

### Run the random tests

`mise run test:fuzz` changes the shared cases at random. The Rust edition writes its answers to a copy of `cases/`, and the Blood tests read that copy. On a failure, the task prints the input and the seed. Add the input to `cases/` before you fix the difference.

CI uses the same seed for each pull request. Each night, the workflow in `.github/workflows/fuzz.yml` runs 20 rounds with new seeds. If one fails, it opens the issue "Random tests fail", or comments on it if it is still open. `FUZZ_SEED=2 mise run test:fuzz` uses another seed, and `mise run test:fuzz 20` runs 20 rounds.

A new parser needs such a test, and so does any other code that reads input from a client:

1. Put its cases in a file in `cases/`, and read them from a test in each edition.
2. In the Rust test file, add an ignored test whose name starts with `write_random_`. It makes inputs with `random_inputs` and writes them with their answers, in the format of the case file. `tests/fields.rs` is a short example.

`test:fuzz` finds the new test and the Blood test for its file by itself.

### Keep the speed

`test:speed` counts the instructions of each benchmark for your branch and for the newest commit of `main` that the branch has. In CI, that is the current `main`. The merge queue does not compare, because the changes of all pull requests in it would add up. It fails if a benchmark needs over 5% more instructions in Rust, or over 10% more in Blood.

The limits come from measurements. The same commit gave the same counts on three CI machines with CPUs from Intel and AMD, while the time differed by up to 52% between two runs on one machine. A count can still move without a change to the code that it measures, because the compiler then arranges the program in another way. Over 12 commits, that moved a count by up to 3% in Rust and 7% in Blood, except for `request_query` in Blood, which moved by 19%. A new benchmark can do this too. In Blood, one moved the unrelated `headers_get` by 58%. In Rust, new modules and their benchmarks moved the unrelated `cookie_get` by 5.4%, which is above the limit. If an unrelated benchmark gets slower, count again without your new benchmark to see if your code is the cause.

If a benchmark is above the limit, make the code faster. If the slower result has a good reason, or the code that it measures did not change, add a line with that reason to the message of a commit in your pull request:

```text
Slower: rust http1_encode: each response now has a Date header
```

Each line accepts one benchmark of one edition, `rust` or `blood`. After the merge, the next pull request has to keep the new count.

The counts of two computers can differ, so compare only counts from the same run. To compare the time as well, run `BENCH_BASE=origin/main mise run bench`.

After each merge, the workflow `bench-history.yml` counts the new commit and adds the result to the branch `bench-history`. The page [Benchmarks](https://hatai.github.io/hokuchi/benchmarks) shows these results over time.

### Meet the coverage and mutation limits

Coverage shows which code the tests run. A mutation test changes the code, such as the value that a function returns, and expects a test to fail.

- [cargo-llvm-cov](https://github.com/taiki-e/cargo-llvm-cov) fails when the tests in Rust cover less than 95% of the lines or of the regions. Doctests do not count. Blood has no coverage check yet.
- [cargo-mutants](https://mutants.rs) for Rust and [Pathogen](https://github.com/drj613/pathogen) for Blood fail when the tests miss a single mutant. `scripts/pathogen.sh` builds Pathogen on the first run.

A pull request runs the mutation tests only for the lines that it changes. Each push to `main` runs them for all the code, because a change can also leave a mutant uncaught in a line that it does not touch. If a check fails on `main`, CI opens the issue "CI fails on main", or comments on it if it is still open. Fix the failure in a new pull request, then close the issue.

While you work, `mise run mutants:changed` runs only the mutation tests, for the lines that differ from `main`. `mise run mutants:rust` and `mise run mutants:blood` test all the code, which can take more than an hour. CI therefore shares the work between machines with `MUTANTS_SHARD`.

When a mutant survives, add a test that catches it. If the mutant behaves exactly like the original code, no test can catch it. Accept it with a reason:

- In Rust, add a pattern to `exclude_re` in `.cargo/mutants.toml`, with the reason in a comment.
- In Blood, run `sh scripts/pathogen.sh FILE.blood:LINE --accept "REASON"` and commit `pathogen-accepted.json`. An accepted mutant counts again when the function around it changes. `node scripts/check-accepted.mjs` lists these without a run of the tests.

A condition that only skips work often survives, because the result stays the same. In Blood, a test function with `@budget(max_heap_allocs: N)` catches it if the extra work allocates memory. Use strings of more than 30 characters, because shorter ones need no allocation.

## Change the code

1. Open an issue first if you want to add a feature or change the API.
2. Write the change in Rust in `src/`, or in `crates/hokuchi-runtime/` if it calls the operating system. Put its test cases in `cases/`, and read them from a test in `tests/`.
3. Port the change to Blood in `blood/`, and read the same test cases.
4. If the Blood version leads to a better design, bring it back to Rust.
5. Update the status table in the README if the change adds a part.

One pull request can stop after step 2. State in the pull request which steps are left.

Three rules apply to every change:

- Do not add a dependency to either edition. Rust `dev-dependencies` need a reason in the pull request.
- Include the benchmark and its results when you claim that a change is faster.
- Update the English and the Japanese version of a document together. The English version is the source.

## Release a version

A tag publishes both editions. The Blood edition is the tag itself, because Blood installs it from Git. The workflow in `.github/workflows/release.yml` publishes the crates and the [GitHub Release](https://github.com/hatai/hokuchi/releases). Nobody can replace a published version, on crates.io or on GitHub.

1. Open a pull request that prepares the release:
   - Set the version in `Cargo.toml`, `crates/hokuchi-runtime/Cargo.toml`, `blood/package.blood`, `blood-files/package.blood`, `blood-remote/package.blood`, `blood-signals/package.blood` and `blood-unix/package.blood`. `Cargo.toml` also has the version of `hokuchi-runtime` under `[dependencies]`. Run `cargo update --workspace` to update `Cargo.lock`.
   - Run `for file in integrations/*/Cargo.toml; do cargo update --workspace --manifest-path "$file"; done` to update the `Cargo.lock` of each program there.
   - In `CHANGELOG.md` and `CHANGELOG.ja.md`, replace the "not released yet" in the heading of the version with the date: `## 0.1.0 (2027-01-31)`.
   - For a new minor version, compare the speed with the last release, such as `BENCH_BASE=v0.1.1 mise run bench:load`. Update the results in `docs/content/benchmarks.mdx` and `docs/content/ja/benchmarks.mdx`, also where hokuchi got slower.
   - Run `mise run release:notes v0.1.0`. It checks the version and the changelogs, and writes the text of the release to `target/release-notes.md`.

   The workflow does a dry run for this pull request. Its artifact `release` has the files and the text that a tag would publish.
2. After the merge, tag the commit on `main` and push the tag:

   ```sh
   git fetch origin main &&
   git tag v0.1.0 origin/main &&
   git checkout v0.1.0 &&
   git push origin v0.1.0
   ```

   Check out the tag before the push. The `pre-push` hook tests the files in your clone, not the commit that you push.

3. Wait for the workflow. It takes about an hour, because it runs every check of CI with all mutation tests. It stops if the tag, the versions and the changelogs do not match, or if the tag is not on `main`. Then it does these steps:
   - It makes an [attestation](https://hatai.github.io/hokuchi/verify-a-release) of the commit and the workflow for each file of the release.
   - It publishes `hokuchi-runtime` and `hokuchi` to crates.io.
   - It publishes the GitHub Release with [create-gh-release-action](https://github.com/taiki-e/create-gh-release-action). The release has the changelog in both languages, and the files. A version such as `0.2.0-beta.1` becomes a pre-release.

4. Follow the guide in an empty folder with the published version. Then open a pull request that sets the version in the `blood pkg add` command of `docs/content/getting-started.mdx` and `docs/content/ja/getting-started.mdx`. `cargo add` needs no change. Skip this step for a pre-release.

If a job of the workflow fails for a reason outside the code, such as a missing macOS machine, choose **Re-run failed jobs**. A crate that is already on crates.io is skipped. If the code needs a fix and crates.io has no crate of this version yet, delete the tag on GitHub with `git push origin --delete v0.1.0` and in your clone with `git tag -d v0.1.0`. Then fix the problem in a pull request, and tag the new commit. If crates.io already has a crate, use the next version instead.

### Let the workflow publish to crates.io

The repository has no token for crates.io. With [trusted publishing](https://crates.io/docs/trusted-publishing), crates.io gives a token of 30 minutes to the job `crates-io`. An owner of the crates sets this up once, in the settings of `hokuchi` and of `hokuchi-runtime` on crates.io. Add a trusted publisher for GitHub with these values:

| Field | Value |
| --- | --- |
| Repository owner | `hatai` |
| Repository name | `hokuchi` |
| Workflow filename | `release.yml` |
| Environment | `release` |

In the settings of the GitHub repository, limit the environment `release` to tags that match `v*`. A new crate needs a first version that a person publishes, before it can have a trusted publisher.

### Withdraw a broken release

A published version stays available, so that the programs that use it still build. Withdraw it to keep new users away from it:

1. Rust: yank the version. Cargo then no longer chooses it for a program, unless its `Cargo.lock` already has it. You need an API token from [crates.io](https://crates.io/settings/tokens) with the scope `yank`.

   ```sh
   cargo login &&
   cargo yank hokuchi@0.2.0
   cargo logout
   ```

   If the problem is in `hokuchi-runtime`, yank that crate too. `cargo yank --undo` takes a yank back.
2. Blood: there is no yank. Blood installs only the tag that a user names, so correct the places that name it. Open a pull request that sets the last good version in the `blood pkg add` command of the guides, and adds "withdrawn" to the heading of the broken version in both changelogs: `## 0.2.0 (2027-01-31, withdrawn)`. `lint:release` then refuses guides that install it. Do not delete the tag or the release. Programs that use the tag could no longer install it, and GitHub never allows the same tag again.
3. Edit the text of the GitHub Release. Say at the top, in English and Japanese, what is broken and which version to use. Remove the mark "Latest" if it has one.
4. Fix the problem in a new version, and name the broken version in its changelog. For a vulnerability, also publish an advisory, as [SECURITY.md](SECURITY.md) describes.
