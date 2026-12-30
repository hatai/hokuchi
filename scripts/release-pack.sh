#!/bin/sh
# Writes the files of a release to target/release-files: both crates, and the source of the Blood packages.
# The same commit and the same version of Cargo always give the same crates.
set -eu
cd "$(dirname "$0")/.."

version=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml)
rm -rf target/release-files target/package
mkdir -p target/release-files
# "lint:rust" compiles the packages, so this only packs them.
CARGO_TARGET_DIR=target cargo package --quiet --workspace --locked --no-verify
cp "target/package/hokuchi-$version.crate" "target/package/hokuchi-runtime-$version.crate" target/release-files/
git archive --format=tar.gz --prefix="hokuchi-blood-$version/" --output="target/release-files/hokuchi-blood-$version.tar.gz" HEAD LICENSE workspace.blood blood blood-* examples
(cd target/release-files && shasum -a 256 ./*)
