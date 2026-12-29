#!/bin/sh
# Installs mise and the tools of mise.toml in a Claude Code cloud container.
set -eu
cd "$(dirname "$0")/.."

command -v mise >/dev/null || npm install --global @jdxcode/mise
mise trust
mise install
