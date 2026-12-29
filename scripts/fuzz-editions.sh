#!/bin/sh
# Finds requests, JSON texts and forms that the two editions answer differently.
# The Rust tests write random cases with their answers, and the Blood tests for the shared cases
# read them. FUZZ_SEED selects other random cases.
set -eu
cd "$(dirname "$0")/.."
dir=$PWD/target/fuzz

rm -rf "$dir"
mkdir -p "$dir"
cp -R cases "$dir/cases"
git ls-files -z --cached --others --exclude-standard blood | xargs -0 tar -cf - | tar -xf - -C "$dir"
FUZZ_CASES=$dir/cases cargo test --locked --test http1 --test json --test fields -- --ignored write_random
cd "$dir/blood"
blood test --engine native -k 'shared http1 request cases'
blood test --engine native -k 'shared json'
blood test --engine native -k 'shared field cases'
