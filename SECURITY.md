# Security policy

[日本語](SECURITY.ja.md)

## Supported versions

raden has no release yet. Security fixes go to the `main` branch only.

Do not use raden in production. The Blood language is also pre-alpha.

## Report a vulnerability

Do not open a public issue for a vulnerability. [Report it privately on GitHub](https://github.com/hatai/raden/security/advisories/new) instead.

Include this information in the report:

- The edition that is affected: Rust, Blood, or both.
- The commit that you tested.
- The steps or the code that reproduce the problem.
- What an attacker can do with it.

The two editions share a design, so one flaw can exist in both. The maintainer checks both editions for each report, and publishes an advisory when the fix is on `main`.
