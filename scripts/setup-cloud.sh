#!/bin/sh
# Installs mise and the tools of mise.toml in a Claude Code cloud container.
set -eu
cd "$(dirname "$0")/.."

command -v mise >/dev/null || npm install --global @jdxcode/mise
mise trust
# The bootstrap task installs all Git hooks. They stay off here, because CI runs the same checks.
mise bootstrap --yes --skip task

# A cloud container clones without origin/HEAD. The code-review and security-review skills compare with it.
git fetch origin +refs/heads/main:refs/remotes/origin/main
git remote set-head origin main

# claude is not signed in here, so roborev needs a token of its own to review commits.
# CLAUDE_CODE_OAUTH_TOKEN could also change how the cloud session signs in, so the variable has another name.
if [ -n "${ROBOREV_CLAUDE_CODE_OAUTH_TOKEN:-}" ]; then
  mkdir -p ~/.roborev
  cat >~/.roborev/claude <<'EOF'
#!/bin/sh
CLAUDE_CODE_OAUTH_TOKEN=$ROBOREV_CLAUDE_CODE_OAUTH_TOKEN exec claude "$@"
EOF
  chmod +x ~/.roborev/claude
  echo "claude_code_cmd = \"$HOME/.roborev/claude\"" >~/.roborev/config.toml

  hook=$(git rev-parse --git-path hooks)/post-commit
  if [ ! -e "$hook" ]; then
    printf '#!/bin/sh\nexec mise exec -- hk run post-commit\n' >"$hook"
    chmod +x "$hook"
  fi
fi
