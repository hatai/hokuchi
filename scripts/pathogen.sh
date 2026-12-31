#!/bin/sh
# Runs Pathogen, a mutation tester for Blood, and builds it on the first run.
# Pathogen publishes no binaries, so this pins a commit. Renovate updates both lines.
# It runs in blood/, because the tests read files relative to that folder.
set -eu
cd "$(dirname "$0")/../blood"
version=v0.3.2
commit=70c290036ad5e35118f796083cf0e4dc96bc1e93
scripts=$(cd ../scripts && pwd)
dir=$(cd .. && pwd)/target/pathogen/$version-$commit

if [ ! -x "$dir/pathogen" ]; then
	rm -rf "$dir"
	git init --quiet "$dir"
	git -C "$dir" fetch --quiet --depth 1 https://github.com/drj613/pathogen "$commit"
	git -C "$dir" checkout --quiet FETCH_HEAD
	(cd "$dir" && blood build pathogen_cli.main --release -o pathogen)
fi

# A target can also start with `blood/`, like the paths in the reports of Pathogen.
for argument; do
	shift
	case $argument in
	blood/*.blood | blood/*.blood:*) set -- "$@" "${argument#blood/}" ;;
	*) set -- "$@" "$argument" ;;
	esac
done

exec "$dir/pathogen" --blood "$scripts/blood-mutant.sh" "$@"
