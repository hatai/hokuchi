# Security policy

[日本語](SECURITY.ja.md)

## Supported versions

Only the latest version gets security fixes. They go to the `main` branch, and the next release has them.

Do not use hokuchi in production. The Blood language is also pre-alpha.

## Report a vulnerability

Do not open a public issue for a vulnerability. [Report it privately on GitHub](https://github.com/hatai/hokuchi/security/advisories/new) instead.

Include this information in the report:

- The edition that is affected: Rust, Blood, or both.
- The version or the commit that you tested.
- The steps or the code that reproduce the problem.
- What an attacker can do with it.

The two editions share a design, so one flaw can exist in both. The maintainer checks both editions for each report, and publishes an advisory when a release has the fix.

## Security review guidelines

Use these guidelines to review a change for security. [REVIEW.md](REVIEW.md) holds the rules for every other review.

### What to trust

- **Do not trust** any byte from a connection: the method, the target, the headers, the body, and every value that hokuchi decodes from them.
- **Trust** the code of the application that uses hokuchi, such as its route patterns and its limits. The values that this code passes on can still come from a client, so hokuchi must refuse a header value with a line break.

### What to check

- **Message boundaries.** A proxy and hokuchi must agree on where a request ends, or an attacker can smuggle a request past the proxy. Refuse a message with more than one meaning, such as one with both `Content-Length` and `Transfer-Encoding`. Do not repair it.
- **Values from a second place.** A value that replaces another one, such as the host from the header of a proxy, passes every check that the first one passed. Otherwise, a handler gets what the parser would have refused.
- **Response splitting.** No value can add a line break to the headers of a response. Code that writes to `Headers` without its checks must show why the bytes are safe.
- **Resource use.** A client cannot make hokuchi use memory, time, or stack without a limit. Look for a buffer that grows before its limit is checked, recursion without a maximum depth, and work that grows with the square of the input.
- **Panics.** No input from a client causes a panic, an index out of bounds, or an integer overflow. Check `unwrap`, `expect`, slices, and arithmetic on lengths.
- **Paths and decoding.** hokuchi splits a path before it decodes the segments, and decodes each value once. A change to this order, or a second decoding, can let a request pass a check in middleware and reach another route.
- **Access.** A header that decides who may pass, such as `Authorization`, counts only if the request has it once. Comparing a secret takes the same time for a wrong name as for a wrong password. The examples in the docs keep to this too, and none falls back to a known password.
- **Error messages.** The client does not see the message of an error unless the application sends it.
- **`unsafe` code.** It is only in `crates/hokuchi-runtime`. Check that each `SAFETY` comment is true, that buffers and file descriptors live long enough, that nothing closes a descriptor twice, and that the result of each system call is checked.
- **Capabilities and dependencies.** `blood/package.blood` gains a capability only for code that does I/O. Neither edition gains a dependency.
- **CI.** A workflow gives each job only the permissions that it needs, and does not give secrets to code from a fork. Text from a pull request, such as its title, does not go directly into a shell command.

Check the same flaw in the other edition, even if the change touches only one.

### What not to report

- A missing protection in a part that the [status table](README.md#status) lists as not built. For example, connection timeouts belong to the HTTP server.
- A flaw that needs an attacker who already controls the code of the application.

### How to report a finding

Name the input, the path that it takes through the code, and what the attacker gains. The person who fixes the flaw adds a test that fails without the fix. If both editions can read the input, it goes in `cases/`.

If the flaw is only in the pull request, report it there. If it is already on `main`, [report it privately](#report-a-vulnerability) and do not write about it in the pull request.
