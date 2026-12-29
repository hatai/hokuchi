#!/bin/sh
# Runs the mutation tests only for the source files that differ from the main branch.
# CI runs them for every file.
set -eu
cd "$(dirname "$0")/.."
base=$(git merge-base origin/main HEAD)

# The file names have no spaces, so they can become separate arguments.
rust=$(git diff --name-only --diff-filter=d "$base" -- 'src/*.rs')
if [ -n "$rust" ]; then
	# shellcheck disable=SC2046,SC2086
	cargo mutants $(printf -- '-f %s ' $rust) --output target -- --locked
fi

blood=$(git diff --name-only --diff-filter=d --relative=blood "$base" -- 'blood/*.blood' | grep -v '_tests\.blood$' || true)
if [ -n "$blood" ]; then
	# shellcheck disable=SC2086
	sh scripts/pathogen.sh --break 100 $blood
fi
