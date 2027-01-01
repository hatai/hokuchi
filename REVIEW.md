# Review instructions

These rules are for the agents that review commits. [AGENTS.md](AGENTS.md) holds the rules for the agents that write code.

Report a problem only if you can name an input or a state that makes the code fail, or a rule below that the commit breaks. Skip style, because the formatters and the linters check it.

Look for these problems first:

- One edition behaves differently from the other. `src/` is Rust and `blood/` is Blood. A commit can change only one edition, because the port can come later. Report a commit that claims to port a change but changes the behavior.
- Code panics, reads out of bounds, or loops without a limit on bytes from the network.
- Middleware replaces the body but keeps a header that describes the old one, such as `content-length` or `content-digest`. An `etag` is wrong only if one URL can have both bodies.
- Middleware in Blood replaces or removes a header, but a document says that this works for every response. The response after `Context.read` or `Context.collect` comes later and keeps its own headers.
- Code that matches a path itself ignores an option of the app, such as `AppOptions::strict`, so it disagrees with the routes.
- Code that runs other middleware works only alone. Check it inside itself, around a response that comes later in Blood, and with a part that runs the rest twice.
- Middleware in Blood uses the status or the body of the response from `next.run`. A response that waits, such as after `Context.read`, `Context.file` or `Context.call`, has the status 200 and no body yet. `Context.call_after` gives the final response.
- A test case is missing for new behavior. Shared cases are in `cases/*.tsv`.
- A test expects a connection or data right after the other side sent it. It can arrive a moment later, on macOS and on a busy Linux machine, so the test has to wait or try again. This also holds for a test that stops the server right after a client sent its request. It also holds for the log, because a Blood server writes the records after its answer, and loses them if a signal ends it before.
- A test sleeps to give the other side time, but that side can start only after something that happens after the sleep, such as the close of a client that a `defer` does at the end of the iteration. Then the next step races with that work, and a mutant that dies on a quiet machine survives in CI, where four run at once. The test waits for a sign that the event has happened, such as a count of the server, and sleeps only after that.
- A program in `integrations/` turns the message of a library into an answer, but its `cases.tsv` shows only one kind of error. Readers copy that code, so look for a case for each kind, such as a wrong type, a missing field, and broken syntax.
- A test expects the system to buffer a certain amount of data, or to report progress within a short time. Linux and macOS differ here: macOS can hold back 1 MiB before it reports progress. The test needs a wide margin on both.
- A test compares a measured time with a fixed upper limit. A wrong calculation can stay below it on a machine that has just started, because some clocks count from that start. The test has to measure the time around the call too, and compare with that.
- A queue drops entries when it is full, but reports the loss only at a moment that a steady load never reaches, such as when the queue is empty.
- Code clones, wakes or drops a `Waker`, or drops a value of the user, while it holds a lock. All of these can run any code. A waker that owns the other side of a channel then locks it again and waits forever. A `Drop` that panics can also stop the wakes that come after it.
- A state still holds a waker when the only side that could use it is gone. The waker can own the state, which then never ends.
- A future returns `Pending` on every poll while the budget of the executor (`spend`) is empty. If another executor runs inside `block_on`, nobody renews the budget, and the future never ends. It has to give way at most once, as `must_give_way` does.
- A connection of the Blood server has several deadlines, and the code handles only one of them when two end at the same time. `end_timer` closes a connection whose next deadline stays the same, so each turn has to move every deadline that is over. The test needs a case in which both end in one turn.
- An example calculates with a number that the client sends, but fails for the largest number, or for text that is no number. Users copy the examples.
- `unsafe` code in `crates/hokuchi-runtime` has no `SAFETY` comment, or its comment is wrong.
- The status table in `README.md` says "Works" for the Blood edition, but the feature needs another package of the workspace. Then the table has the name of the package.
- A document describes a feature that does not work yet, or claims a speedup without a benchmark.
- An English document changes and its Japanese version does not, or the reverse.

Do not ask for these changes:

- A new dependency. Both editions use only their standard library.
- Proof that a function of the Blood `std` exists or has the right signature. CI compiles every Blood file, so a wrong call cannot reach `main`.
- Japanese comments in the examples of `docs/content/ja/`. `lint:doc-examples` requires the same code as on the English page, with its comments.
- Compatibility code. Before v1.0, a minor version can change the API.
- Changes to `.agents/skills/` and `.claude/skills/`. They hold third-party files.
