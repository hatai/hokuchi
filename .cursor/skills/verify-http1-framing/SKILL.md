---
name: verify-http1-framing
description: "Check that RequestParser gives each HTTP/1 connection one body framing. Use when changing src/http1.rs, blood/http1.blood, Content-Length, Transfer-Encoding, chunked bodies, request smuggling, or pipelined requests."
---

# Verify HTTP/1 body framing

`RequestParser` promises that a proxy in front and hokuchi agree on where a request ends. A request that has both `Content-Length` and `Transfer-Encoding`, two lengths, or a `Transfer-Encoding` that does not end in one `chunked`, has more than one meaning. If hokuchi accepts it, a proxy can treat the leftover bytes as a second request the client did not send.

This check runs the real parsers, not a model of them. Kani and other Rust verifiers are not in `mise.toml`, and Blood has no verifier that runs on its code. The check therefore enumerates every connection in the bound below and feeds each one to `RequestParser` in Rust and in Blood.

## Property

For every connection in the bound, `RequestParser` accepts a request only when RFC 9112 section 6.3 gives that request one body, the body bytes are the ones that framing names, and any bytes after that request are the next request on a kept-alive HTTP/1.1 connection. The same bytes pushed one at a time give the same result as the whole buffer.

Harm: a client can hide a second request in the body of the first, and a proxy can send that hidden request to the app.

## When a change needs this check

Run it after a change to any of these:

- `src/http1.rs`: `RequestParser`, `body_state`, `content_length`, `split_chunk_size`, `tokens`
- `blood/http1.blood`: `RequestParser`, `body_state`, `content_length`, `start_chunk`, `header_tokens`
- header storage that those functions read: `src/headers.rs`, `blood/headers.blood`

Also run it when a change alters how `parse` treats leftover bytes after a body.

## Run

From the repository root, with the tools of `mise.toml` on `PATH` (`mise exec --` if they are not):

```sh
node .cursor/skills/verify-http1-framing/check.mjs
```

The script builds `.cursor/skills/verify-http1-framing/rust` and the Blood harness in `verify/http1_framing`, generates the connections, and compares each parser answer with an oracle in `check.mjs`. The Blood build runs in a workspace under `target/verify-http1-framing`, because a package that is not a member of a workspace cannot depend on hokuchi, and the repository workspace is the published Blood package list. The oracle is written from RFC 9112 section 6.3. It does not call hokuchi.

A pass prints one line with the number of connections. A failure prints the connection, the oracle, and the parser, for Rust or for Blood.

## Bound and what is left out

The bound is 87 connections. Each is a `GET` or `POST` to `/` with `Host: a`, HTTP/1.1 or HTTP/1.0, and one of: no body headers; `Content-Length` 0, 2, or 002; a missing body byte; a following `GET /next`; two `Content-Length` headers; an empty, signed, or comma length; `Transfer-Encoding: chunked` in the spellings the parser accepts; a chunk extension; a trailer; a cut-off chunked body; `chunked` twice; `gzip` with or without `chunked`; empty or `xchunked` coding; `Content-Length` together with `chunked`. HTTP/1.1 cases also run with `Connection: close`. Two further cases pipeline `GET /` and `GET /next`, and leave leftover bytes after HTTP/1.0.

Each connection is pushed as a whole buffer and one byte at a time.

Left out: streaming with `parse_or_stream`, `Expect: 100-continue`, header and body size limits, request-line syntax, Host rules, response encoding in `Framing`, the server read loop, and any input outside this list. Shared cases in `cases/http1_requests.tsv` and `mise run test:fuzz` still cover those. A pass here is a pass on this bound, not on every HTTP/1 input.

## Coverage record

Last confirmed that this check describes the code: `c821842f5684cc877f87c4b5d8114f79a2119783`.

Move that commit forward only after you have read the covered functions at the new commit and confirmed that the oracle still states the same promise, then rerun the check.

## Read a failure

1. Reproduce with the printed input. The oracle line is what RFC 9112 framing requires. The parser line is what `RequestParser` returned: `msg METHOD PATH BODYHEX KEEP`, then `end idle`, `end wait`, or `end err KIND`.
2. If the parser accepted a request the oracle refused, or took a different body or a different next request, that is a bug in the parser. Report the input and both lines. Do not change the oracle to match the parser.
3. If the documented promise of `RequestParser` changed on purpose, cite the doc comment, a case in `cases/http1_requests.tsv`, or the changelog, then change the oracle and this skill to the new promise and rerun.
4. If the harness crashed, or Blood and Rust disagree while each matches a different reading of a well-formed request, treat that as a bug in the edition that left the oracle.
5. One-byte delivery that differs from the whole buffer is a bug in the parser state, even when the whole buffer matches the oracle.

## Update the check

When covered code changes:

1. Diff the covered files from the sync commit to the current commit. A rename or a move still counts.
2. If a step that was one action is now two, or a new header path reaches `body_state`, extend the generator in `check.mjs` so the new path is in the bound.
3. Change the oracle only for a promise that changed on purpose.
4. Rerun. On a pass, set the sync commit to the commit you confirmed.

`/maintain-formal-verification-skill` is the upkeep loop after merges that skipped this skill.
