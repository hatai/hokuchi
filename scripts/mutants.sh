#!/bin/sh
# Runs the mutation tests of one edition: `mutants.sh rust` or `mutants.sh blood`.
# Set MUTANTS_SINCE to a Git ref, such as origin/main, to test only the lines that changed since
# the branch left that ref. Without it, this tests all the code.
set -eu
cd "$(dirname "$0")/.."
since=${MUTANTS_SINCE:-}

case ${1:-} in
rust)
	# With a shared target directory, a later build can take the code of a mutant for the real one.
	unset CARGO_TARGET_DIR
	# cargo-mutants skips a file that it cannot find, for example because of #[cfg_attr(path)], and
	# only prints a warning.
	mkdir -p target
	cargo mutants --workspace --list-files | sort >target/mutants-files
	skipped=$(git ls-files 'src/*.rs' 'crates/*/src/*.rs' | sort | comm -23 - target/mutants-files)
	if [ -n "$skipped" ]; then
		printf 'cargo-mutants does not find these files:\n%s\n' "$skipped" >&2
		exit 1
	fi

	set -- --workspace --test-tool nextest --profile mutants --output target
	if [ -n "$since" ]; then
		base=$(git merge-base "$since" HEAD)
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
	[ -n "$since" ] || exec sh scripts/pathogen.sh --break 100
	sh scripts/pathogen.sh --break 100 --since "$since"
	# Pathogen forgets an accepted mutant when the code around it changes, also when its own line stays the
	# same. So this tests these lines again, or only a push to main would notice it.
	lines=$(node scripts/accepted-lines.mjs "$(git merge-base "$since" HEAD)")
	# shellcheck disable=SC2086 # Each line of the list is an argument.
	[ -z "$lines" ] || exec sh scripts/pathogen.sh --break 100 $lines
	;;
*)
	echo 'usage: mutants.sh rust|blood' >&2
	exit 2
	;;
esac
