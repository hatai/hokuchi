# hokuchi

[日本語](README.ja.md) | [Documentation](https://hatai.github.io/hokuchi/)

hokuchi (火口, "tinder") is a web framework with no dependencies, written in both Rust and [Blood](https://github.com/anomalyco/blood). Its API takes after [Hono](https://hono.dev).

> [!WARNING]
> hokuchi is at the start of its development. Its server has no TLS yet, so do not open it to the internet.

## Status

| Part | Rust | Blood |
| --- | --- | --- |
| HTTP methods | Works | Works |
| Headers | Works | Works |
| Requests and responses | Works | Works |
| Query strings and URL-encoded forms | Works | Works |
| HTTP dates | Works | Works |
| `ETag` and conditional requests | Works | Works |
| Choosing the format, language and compression that the client prefers | Works | Works |
| Detecting the language from the path, the query, a cookie or the header | Works | Works |
| Cookies, also with a signature | Works | Works |
| Base64, with the standard or the URL alphabet | Works | `std.enc` |
| Hashes: SHA-1, SHA-256, SHA-384 and SHA-512 | Works | `std.crypto` |
| HMAC with SHA-256, SHA-384 and SHA-512, and a comparison for secrets | Works | `std.crypto` |
| Random bytes in handlers, for tokens and session IDs | Works | Works |
| Signing and checking JSON Web Tokens with HS256, HS384 and HS512, also their time, issuer and audience | Works | Works |
| Router | Works | Works |
| App and handlers, without a server | Works | Works |
| Middleware and error handling | Works | Works |
| Errors with a status, also as `application/problem+json` | Works | Works |
| Typed input from the path, the query, the headers, URL-encoded forms and JSON, with an answer that names every wrong value | Works | Works |
| State that handlers share, and values for one request | Works | Works |
| Middleware for logs, request IDs, `Server-Timing`, CORS, a body limit, and a slash at the end | Works | Works |
| Logs with levels and fields, as text or JSON | Works | Works |
| Mounting an app under a path | Works | Works |
| Middleware that answers with 405 and `Allow`, and answers `OPTIONS` | Works | Works |
| Combining middleware with `some`, `every` and `except` | Works | Works |
| Middleware for secure headers, and against CSRF | Works | Works |
| Middleware for Basic and Bearer authentication | Works | Works |
| App options: a base path, and a `/` at the end that does not count | Works | Works |
| Forms that send `PUT`, `PATCH` and `DELETE` | Works | Works |
| Time limit for handlers | Works | Handlers cannot wait |
| Routes by host name, and a list of allowed hosts | Works | Works |
| HTTP/1.1 parser and serializer, without I/O | Works | Works |
| WebSocket handshake and messages, without I/O. The server cannot open a WebSocket yet | Works | Works |
| HTTP/1.1 server | Works | Works |
| Response bodies that a handler sends in pieces | Works | Works |
| Server-sent events, with comments that keep a quiet connection open | Works | Works |
| Request bodies that a handler reads in pieces, and `Expect: 100-continue` | Works | Works |
| Forms with files (`multipart/form-data`), read in pieces | Works | Works |
| Server settings: time limits, size limits, and a limit on connections | Works | Works |
| The address of the client | Works | `hokuchi_remote` |
| Client address from the headers of trusted proxies (`Forwarded`, `X-Forwarded-For`) | Works | `hokuchi_remote` |
| Files from a folder, with `ETag`, `Last-Modified` and `Range` | Works | `hokuchi_files` |
| `index.html`, single-page apps, `Cache-Control` and downloads | Works | `hokuchi_files` |
| Server at a Unix socket | Works | `hokuchi_unix` |
| Server on Windows, next to Linux and macOS | Works | Works, as far as Blood supports Windows |
| Channels with a limit, from many senders to one receiver | Works | `std.sync`, but not in handlers |
| Broadcasts, from many senders to many receivers | Works | Works, but cannot wait for a message |
| Server stops on SIGTERM and Ctrl+C after its open requests | Works | `hokuchi_signals` |
| JSON values, and JSON as your own types | Works | `std.json` |
| JSON requests and responses, also with indentation | Works | Works |

The [milestones](https://github.com/hatai/hokuchi/milestones) hold the plan up to v1.0.

## Design

- **No dependencies.** The Rust edition uses only the Rust standard library, and the Blood edition uses only `std`. CI fails when either edition gains a dependency.
- **Its own async runtime.** [Tokio](https://tokio.rs) is a reference for the design of the runtime, not a dependency.
- **Two editions.** The Rust crate and the Blood package offer the same features. You can use either one.

## How hokuchi is written

Each feature goes through three steps:

1. Write it in Rust.
2. Rewrite it in Blood, and optimize it for speed.
3. Bring what the Blood version taught us back to Rust.

The Blood code stays in the repository as the Blood edition. [Development flow](https://hatai.github.io/hokuchi/development-flow) explains the steps.

## Repository layout

| Path | Content |
| --- | --- |
| `src/` | The Rust crate |
| `crates/hokuchi-runtime/` | The async runtime for Rust. It is the only crate with `unsafe`. |
| `blood/` | The Blood package |
| `blood-*/` | Blood packages for features that need another capability, such as files and signals |
| `examples/` | Apps that work, each in Rust and in Blood |
| `integrations/` | Programs that use hokuchi with other libraries, such as a database client, a logging library or serde. They are not part of the crates. |
| `docs/` | The documentation site, built with [Blume](https://useblume.dev) |

## Work on hokuchi

Install [mise](https://mise.jdx.dev), then run the commands below. Blood also needs Clang 16 or newer, which `mise bootstrap` installs only on Linux.

```sh
mise bootstrap    # install the tools and the Git hooks, and Clang on Linux
mise run check    # run every check that CI runs
```

[CONTRIBUTING.md](CONTRIBUTING.md) has the details.

## License

[MIT](LICENSE)
