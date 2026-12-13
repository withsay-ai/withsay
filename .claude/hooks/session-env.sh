#!/bin/sh
# SessionStart: keep every command in this session away from the real Withsay setup,
# and warn when a submodule is not at the commit core pins.
set -u
root="${CLAUDE_PROJECT_DIR:-$(pwd)}"
scratch="$(mktemp -d "${TMPDIR:-/tmp}/withsay-claude.XXXXXX")"
mkdir -p "$scratch/withsay-home" "$scratch/keys"
if [ -n "${CLAUDE_ENV_FILE:-}" ]; then
  {
    echo "export WITHSAY_HOME='$scratch/withsay-home'"
    echo "export WITHSAY_KEY_DIR='$scratch/keys'"
    echo "export WITHSAY_SYSTEM_CONFIG='$scratch/no-such-system-config.toml'"
    echo "export WITHSAY_BIN='$root/target/debug/withsay'"
  } >> "$CLAUDE_ENV_FILE"
fi
echo "Withsay scratch home for this session: $scratch/withsay-home"
off="$(git -C "$root" submodule status 2>/dev/null | grep -E '^[-+U]' || true)"
if [ -n "$off" ]; then
  echo "Warning: these submodules are not at core's pinned commit (+ moved, - not checked out):"
  echo "$off"
fi
exit 0
