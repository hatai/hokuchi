#!/bin/sh
# Fails when hokuchi gains a runtime or build dependency in Rust or Blood.
set -eu
cd "$(dirname "$0")/.."

# cargo tree prints the folder of each crate that has one. The crates of this workspace are allowed.
tree=$(cargo tree --workspace --locked --edges normal,build --target all --all-features --prefix none)
others=$(printf '%s\n' "$tree" | grep -vF -e "($PWD)" -e "($PWD/crates/" | grep . || true)
if [ -n "$others" ]; then
	printf 'hokuchi must have no Rust dependencies, but cargo tree reports:\n%s\n' "$others" >&2
	exit 1
fi

if grep -Eq '^[[:space:]]*deps:' blood/package.blood; then
	echo 'hokuchi must have no Blood dependencies: remove "deps" from blood/package.blood' >&2
	exit 1
fi
