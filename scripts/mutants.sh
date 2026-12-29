#!/bin/sh
# Runs the mutation tests of one edition: `mutants.sh rust` or `mutants.sh blood`.
# Set MUTANTS_SINCE to a Git ref, such as origin/main, to test only the lines that changed since
# the branch left that ref. Without it, this tests all the code.
set -eu
cd "$(dirname "$0")/.."
since=${MUTANTS_SINCE:-}

case ${1:-} in
rust)
	set -- --workspace --test-tool nextest --output target
	if [ -n "$since" ]; then
		base=$(git merge-base "$since" HEAD)
		mkdir -p target
		# cargo-mutants needs the a/ and b/ prefixes, which a Git setting can remove.
		git diff --no-color --no-ext-diff --src-prefix=a/ --dst-prefix=b/ "$base" -- '*.rs' >target/mutants.diff
		set -- "$@" --in-diff target/mutants.diff
	fi
	# Each system compiles only its own poller. macOS tests no other file, because Linux does.
	case $(uname) in
	Darwin) set -- "$@" --file '**/kqueue.rs' ;;
	*) set -- "$@" --exclude '**/kqueue.rs' ;;
	esac
	exec cargo mutants "$@" -- --locked
	;;
blood)
	exec sh scripts/pathogen.sh --break 100 ${since:+--since "$since"}
	;;
*)
	echo 'usage: mutants.sh rust|blood' >&2
	exit 2
	;;
esac
