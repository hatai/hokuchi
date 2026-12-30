#!/bin/sh
# Fails when a crate other than hokuchi-runtime can use unsafe code.
# The lints of the workspace forbid it, so every other crate must use those lints.
set -eu
cd "$(dirname "$0")/.."

if ! grep -qx 'unsafe_code = "forbid"' Cargo.toml; then
	echo 'Cargo.toml: [workspace.lints.rust] must have unsafe_code = "forbid"' >&2
	exit 1
fi

status=0
for manifest in Cargo.toml crates/*/Cargo.toml; do
	[ "$manifest" = crates/hokuchi-runtime/Cargo.toml ] && continue
	if ! grep -A1 -x '\[lints\]' "$manifest" | grep -qx 'workspace = true'; then
		echo "$manifest: add [lints] with workspace = true, so that unsafe code is refused" >&2
		status=1
	fi
done
exit "$status"
