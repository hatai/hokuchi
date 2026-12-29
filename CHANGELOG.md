# Changelog

[日本語](CHANGELOG.ja.md)

raden follows [Semantic Versioning](https://semver.org). Before v1.0, a minor version can change the API. Both editions have the same version.

## 0.1.0 (not released yet)

The first version. Everything below works in the Rust crate and in the Blood package, unless the text names one edition.

### Apps

- Handlers for each HTTP method, for several methods and paths at once, and for every method.
- Routes with parameters (`/posts/:id`), optional parameters (`/posts/:id?`), patterns (`/posts/:id{[0-9]+}`) and wildcards (`/files/*`).
- Middleware that runs before and after handlers, a handler for errors, and a handler for missing routes.
- Other apps mounted under a path, a base path, and an option that ignores a `/` at the end.
- Routes by host name, and a list of allowed hosts.
- Middleware for `ETag`, and middleware that answers with 405 and `Allow`, and answers `OPTIONS`.
- `App::request` answers a request without a server, so tests need no network.

### Requests and responses

- Headers, query strings, URL-encoded forms, cookies, HTTP dates and conditional requests.
- JSON requests and responses with your own types or any value, and middleware that indents JSON for `?pretty`. The Rust edition brings the code for it, and in Blood, `std.json` does this.

### Server

- An HTTP/1.1 server with keep-alive, pipelining, chunked request bodies, time limits, a limit on the size of a body, a `Date` header, and a stop that finishes the open requests first.
- The Rust server uses several cores. The Blood server uses one core.
- The Rust edition runs on its own async runtime, `raden-runtime`, with tasks, timers and TCP. It uses epoll on Linux and kqueue on macOS.

### Known limits

- The server has no TLS, no HTTP/2, and no limit on the number of connections. Do not open it to the internet.
- Windows does not work yet.
- A handler in Rust cannot await the timers and sockets of `raden-runtime` yet.
