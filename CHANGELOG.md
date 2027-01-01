# Changelog

[日本語](CHANGELOG.ja.md)

hokuchi follows [Semantic Versioning](https://semver.org). Before v1.0, a minor version can change the API. Both editions have the same version.

## 0.2.0 (not released yet)

### Added

- Handlers can share a state, and a middleware can pass values to the handler of the same request. Both have types of your own: `App<State, Vars>`, `App::with_state`, `Context::state` and `Context::vars`. `App::without_state` creates an app that you mount in one with a state. In Rust, all threads of the server share one state. In Blood, each thread has its own, because it also has its own app.
- `Error::http` creates an error with a status and a message for the client. `with_cause` adds a reason for the log, and `with_response` another response.
- `Problem` and `problem_details` answer errors as `application/problem+json` (RFC 9457).
- `Context::valid` reads the path, the query, the headers, a URL-encoded form or a JSON object into typed values. For wrong input, the client gets the status 400 and a list of all wrong values. `Context::valid_or` sends an error of your own.
- `Accept` reads `Accept`, `Accept-Language` and `Accept-Encoding`. Its method `best` chooses the format, the language or the compression that the client prefers, and `vary` adds the header to `Vary`.
- Rust: `gzip` compresses data in the gzip format. Apps in Blood use `std.compress.gzip`. The server does not compress responses by itself.
- `detect_language` is a middleware that finds the language of the client in the path, the query, a cookie or `Accept-Language`, in your order.
- Rust: `Base64` writes bytes as base64 text and reads them back, with the standard or the URL alphabet, and with or without padding. It refuses a text that is not exactly in the chosen variant. Blood has the same variants in `std.enc.Base64`.
- A handler can get random bytes for tokens, session IDs and nonces. In Rust, `random_bytes` returns them from the operating system, on Linux, macOS, and Windows. In Blood, `Context.random_bytes` computes them from the new setting `AppOptions.random_seed`, which `main` fills with random bytes of the operating system. So only your own program needs the capability `.Random`. Without random bytes or a seed, both return an error.
- Rust: `Sha1`, `Sha256`, `Sha384` and `Sha512` compute hashes, also from data that arrives in pieces. Blood has the same types in `std.crypto`. Nobody has audited either implementation for security.
- Rust: `HmacSha256`, `HmacSha384` and `HmacSha512` sign data with a secret key, and `verify` checks the tag. `constant_time_eq` compares two secrets in a time that does not show where they differ. Blood has the same in `std.crypto`. Nobody has audited either implementation for security.
- `Response::set_signed_cookie` signs a cookie, and `Request::signed_cookie` returns it only if the client has not changed it. `CookieKeys` holds the key, and also accepts older ones, so that you can replace a key without logging everyone out. The signature does not hide the value.
- `Context::log` adds a record with a level and fields to the log. `AppOptions::log_levels` chooses the levels, also for single parts of a program. The log goes to stderr as text or JSON, and requests do not wait for it. In Rust, `App::log_to` and the trait `LogOutput` send it elsewhere. In Blood, the server gives it to `std.Log`, and the layer `hokuchi.StderrLog` writes it.
- Rust: `App::log_with` and the trait `LogBridge` pass the log to a logging library, such as `log` or `tracing`. The library gets each record in the thread of the request, so the record belongs to the current span, and the library decides about the levels.
- The reason for an error that the client gets without details goes to the log.
- Middleware: `logger` logs each request, `request_id` gives each request an ID, `server_timing` tells the client how long the steps of a request took, and `cors` lets pages of other origins use the app. `body_limit` refuses large bodies, and `trim_trailing_slash` and `append_trailing_slash` redirect to the path that exists.
- The middleware `secure_headers` sets headers that protect users in their browser, with the defaults of Hono. `SecureHeaders` changes each one.
- `some`, `every` and `except` combine middleware into rules, such as "one of these must accept the request".
- The middleware `basic_auth` asks for a user name and a password, and `bearer_auth` for a token. Both compare with a list, or ask a function (`basic_auth_with` and `bearer_auth_with`).
- The middleware `csrf` refuses requests that a page of another site makes in the name of the user.
- Rust: the middleware `timeout` stops a handler that waits too long. `hokuchi_runtime::sleep` and `timeout` now work in handlers, because their futures are `Send`.
- Blood: a handler can call a database, or any other package that needs a service, with `Context.call`. `Server.run_with_calls` runs your code for that in tasks of its own. A middleware uses `Context.call_before` and `Context.call_after`.
- The app option `method_override` lets a form send `PUT`, `PATCH` and `DELETE`.
- The server has settings: `ServerOptions` changes its time limits, the size limits of a request, and how many connections can be open at once. Until now, their number had no limit. Now it is 10,000 for all threads together, and further clients wait until a connection ends.
- The server can stop on SIGTERM and SIGINT (Ctrl+C) after it finishes its open requests. In Rust, `Server::run_until_signal` does this. In Blood, use the new package `hokuchi_signals`, because code for signals needs the capability `.Process`.
- `Context::files` sends the files of a folder, and `Context::file` a single one. A client can ask for parts of a file with `Range`. In Blood, the new package `hokuchi_files` reads them, because this needs the capability `.Fs`. `safe_path` turns the path of a request into one that cannot leave a folder. `FileOptions` can also serve a single-page app and set `Cache-Control`, which `CacheControl` builds. `Context::download` sends a file that the browser saves, and `attachment` makes the header for any name. Runtime: `unblock` runs a function that blocks on another thread.
- The server can listen at a Unix socket: with `Server::bind_unix` in Rust, and with the new package `hokuchi_unix` in Blood, which needs the capability `.Fs`.
- The server works on Windows, also with Ctrl+C. The Rust edition needs Windows 11 or Windows Server 2022, and Blood calls its support for Windows experimental.
- WebSocket messages: a reader turns the bytes of a client into messages without I/O, and a function answers the request that opens a WebSocket. The reader joins fragments, limits the size of a message, and refuses what RFC 6455 forbids. The server cannot open a WebSocket yet.
- `remote` of a request tells a handler the address and the port of the client. In Blood, the server gets them from the new package `hokuchi_remote`, which calls a C function.
- `client_ip` of a request returns the address of the client, and `is_https` whether it used HTTPS. With the app option `trusted_proxies`, both read `Forwarded` or `X-Forwarded-For` and similar headers, but only from the proxies in an `AddressRange` that you name.
- A handler can send a response body in pieces while it still produces it, with `Context::stream`. The producer waits for a slow client, and stops when the client leaves. In a test, `Response::collect` (`App.collect` in Blood) returns the whole body.
- `SseEvent` is a server-sent event, which a page receives with `EventSource`. `BodyWriter::write_event` sends it from the producer of `Context::stream_events`, and no value can add a field or another event. While the producer waits, the server sends a comment every 15 seconds, so that proxies keep the connection open. `ServerOptions::comment_time` changes that. `Context::last_event_id` tells a handler where a browser lost its connection. In Blood, `BodyWriter.wait` lets a producer wait without ending the body.
- Runtime: `channel` passes values between handlers, tasks and threads, from any number of senders to one receiver. It has a capacity, and a sender waits while it is full. In Blood, `std.sync.Channel` does the same, but a handler cannot use it yet.
- Runtime: `Broadcast` sends each message to many receivers. Sending never waits, and a slow receiver learns how many messages it has missed. The Blood edition has a `Broadcast` too, which cannot wait for a message.
- A handler can read a request body in pieces, for the paths of `App::stream_requests`. The body then has no limit, and the handler can refuse it before the client sends it. `Context::read` returns the pieces, and `Context::collect` the whole body up to a limit. In Blood, both take a function that creates the response.
- `Context::multipart` reads a form with files (`multipart/form-data`), and gives the content of each file in pieces. `MultipartLimits` limits the number of parts, the size of each part, and the size of the form.

### Changed

- Rust: `Request` has the new fields `stream` and `remote`. Code that lists all fields must add them, or start with `Request::new`.
- Rust: `serve` stops on SIGTERM and SIGINT after it finishes its open requests, and then returns. A second signal ends the process at once. `Server::run` still leaves signals alone.
- Blood: a handler takes `mut c` instead of `move c`, and a middleware calls `next.run(mut c)`. Closures such as `{ c => c.text("Hello") }` replace `{ move c => ... }`.
- Blood: `App.request` needs a `mut` app.
- Blood: `App` and `Context` have no `clone` anymore. A copy of a context would give the same random bytes again.
- Blood: a server needs a layer for `std.Log`, such as `hokuchi.StderrLog(.Text)` or `std.Log.Null`, and hokuchi needs the capability `.Stdio`.
- Blood: a server also needs layers for files and for the addresses of the clients. `hokuchi.Defaults` holds the ones for an app that uses neither. Another app names both: `hokuchi_files.Live` or `hokuchi.NoFiles`, and `hokuchi_remote.Live` or `hokuchi.NoAddresses`.
- `on_error` starts with the status of the error, if it has one.

## 0.1.1 (2026-12-31)

### Fixed

- Blood: a program that installs hokuchi can be compiled. The package did not allow itself the capability `.Scheduler`, which the server needs for its threads, so Blood refused every program that installed 0.1.0. Add `--caps=Scheduler` to `blood pkg add`, or `.Scheduler` to the `caps` of the `Dep`.

The Rust edition has no changes.

## 0.1.0 (2026-12-30)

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
- The server uses all cores in both editions.
- The Rust edition runs on its own async runtime, `hokuchi-runtime`, with tasks, timers and TCP. It uses epoll on Linux and kqueue on macOS.

### Known limits

- The server has no TLS, no HTTP/2, and no limit on the number of connections. Do not open it to the internet.
- Windows does not work yet.
- A handler in Rust cannot await the timers and sockets of `hokuchi-runtime` yet.
