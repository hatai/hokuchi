#!/bin/sh
# Runs the mutation tests of one edition: `mutants.sh rust` or `mutants.sh blood`.
# Set MUTANTS_SINCE to a Git ref, such as origin/main, to test only the lines that changed since
# the branch left that ref. Without it, this tests all the code.
# Set MUTANTS_SHARD to a part of the mutants, from 0/4 to 3/4 for four parts, to share the work between
# machines. This is for all the code, so do not set MUTANTS_SINCE too.
set -eu
cd "$(dirname "$0")/.."
since=${MUTANTS_SINCE:-}
shard=${MUTANTS_SHARD:-}
mkdir -p target

case ${1:-} in
rust)
	# With a shared target directory, a later build can take the code of a mutant for the real one.
	unset CARGO_TARGET_DIR
	# This profile in .config/nextest.toml stops at the first test that fails.
	export NEXTEST_PROFILE=mutants
	# cargo-mutants skips a file that it cannot find, for example because of #[cfg_attr(path)], and
	# only prints a warning.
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
	# The mutants of the runtime take the longest, so consecutive ranges would not take the same time.
	[ -z "$shard" ] || set -- "$@" --shard "$shard" --sharding round-robin
	# Each system compiles only its own files. macOS and Windows test no other one, because Linux does.
	case $(uname) in
	Darwin) set -- "$@" --file '**/kqueue.rs' ;;
	# The shell of Git for Windows
	MINGW* | MSYS*) set -- "$@" --file '**/windows.rs' ;;
	*) set -- "$@" --exclude '**/kqueue.rs' --exclude '**/windows.rs' ;;
	esac
	exec cargo mutants "$@" -- --locked
	;;
blood)
	# This fails before the tests, which take much longer.
	node scripts/check-accepted.mjs
	if [ -n "$shard" ]; then
		# Pathogen has no shards, so each one gets its own lines.
		sh scripts/pathogen.sh --list >target/mutants.list
		lines=$(awk -F: -v shard="$shard" '
			BEGIN { split(shard, part, "/") }
			/^blood\/[^:]*:[0-9]+:/ && !seen[$1 ":" $2]++ && n++ % part[2] == part[1] { print $1 ":" $2 }
		' target/mutants.list)
		if [ -z "$lines" ]; then
			echo "no mutants for the shard $shard" >&2
			exit 1
		fi
		# shellcheck disable=SC2086 # Each line of the list is an argument.
		exec sh scripts/pathogen.sh --break 100 $lines
	fi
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
