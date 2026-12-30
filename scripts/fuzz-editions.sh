#!/bin/sh
# Finds requests, routes, host names, JSON texts and forms that the two editions answer differently.
# The Rust tests write random cases with their answers, and the Blood tests for the shared cases
# read them. FUZZ_SEED selects other random cases.
set -eu
cd "$(dirname "$0")/.."
dir=$PWD/target/fuzz

rm -rf "$dir"
mkdir -p "$dir"
cp -R cases "$dir/cases"
git ls-files -z --cached --others --exclude-standard blood | xargs -0 tar -cf - | tar -xf - -C "$dir"
FUZZ_CASES=$dir/cases cargo test --locked --test http1 --test json --test fields --test router --test hosts -- --ignored write_random
cd "$dir/blood"
blood test --engine native -k 'shared http1 request cases'
blood test --engine native -k 'shared json'
blood test --engine native -k 'shared field cases'
# The random routes take more than 20 of the usual 30 seconds on some machines.
blood test --engine native -k 'shared route' --timeout='hokuchi.shared route pattern cases=120'
blood test --engine native -k 'shared expression'
blood test --engine native -k 'shared host'
