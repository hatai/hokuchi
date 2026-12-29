#!/bin/sh
# Fails when raden gains a runtime or build dependency in Rust or Blood.
set -eu
cd "$(dirname "$0")/.."

tree=$(cargo tree --locked --edges normal,build --target all --all-features --prefix none)
if [ "$(printf '%s\n' "$tree" | wc -l)" -ne 1 ]; then
	printf 'raden must have no Rust dependencies, but cargo tree reports:\n%s\n' "$tree" >&2
	exit 1
fi

if grep -Eq '^[[:space:]]*deps:' blood/package.blood; then
	echo 'raden must have no Blood dependencies: remove "deps" from blood/package.blood' >&2
	exit 1
fi
