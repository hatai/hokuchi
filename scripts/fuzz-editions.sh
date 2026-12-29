#!/bin/sh
# Finds requests that the two editions answer differently.
# The Rust tests write random cases with their answers, and the Blood test for the shared cases
# reads them. FUZZ_SEED selects other random cases.
set -eu
cd "$(dirname "$0")/.."
dir=$PWD/target/fuzz

rm -rf "$dir"
mkdir -p "$dir"
cp -R cases "$dir/cases"
git ls-files -z --cached --others --exclude-standard blood | xargs -0 tar -cf - | tar -xf - -C "$dir"
FUZZ_CASES=$dir/cases/http1_requests.tsv \
	cargo test --locked --test http1 -- --ignored --exact write_random_request_cases
cd "$dir/blood"
blood test --engine native -k 'shared http1 request cases'
