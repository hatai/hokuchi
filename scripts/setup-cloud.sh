#!/bin/sh
# Installs mise and the tools of mise.toml in a Claude Code cloud container.
set -eu
cd "$(dirname "$0")/.."

command -v mise >/dev/null || npm install --global @jdxcode/mise
mise trust
mise install

# A cloud container clones without origin/HEAD. The code-review and security-review skills compare with it.
git fetch origin +refs/heads/main:refs/remotes/origin/main
git remote set-head origin main

# claude is not signed in here, so roborev needs an API key of its own to review commits.
# The other Git hooks stay off, because CI runs the same checks.
if [ -n "${ROBOREV_ANTHROPIC_API_KEY:-}" ]; then
  mkdir -p ~/.roborev
  # roborev 0.80.0 does not expand "${NAME}" in this setting, although its documentation says so.
  rm -f ~/.roborev/config.toml
  (
    umask 077
    printf 'anthropic_api_key = "%s"\n' "$ROBOREV_ANTHROPIC_API_KEY" >~/.roborev/config.toml
  )

  hook=$(git rev-parse --git-path hooks)/post-commit
  if [ ! -e "$hook" ]; then
    printf '#!/bin/sh\nexec mise exec -- hk run post-commit\n' >"$hook"
    chmod +x "$hook"
  fi
fi
