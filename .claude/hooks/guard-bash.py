#!/usr/bin/env python3
"""PreToolUse guard for Bash: block commands that would touch the developer's real agent setup."""
import json
import re
import sys

try:
    cmd = json.load(sys.stdin).get("tool_input", {}).get("command", "")
except Exception:
    sys.exit(0)

home = r"(~|\$HOME|\$\{HOME\})/\.(claude|codex)\b"
rules = [
    (r"\bwithsay\s+(init|uninstall)\b", "withsay init/uninstall changes a real agent setup"),
    (r"\bwithsay\s+hook\s+\S*\s*install", "installing Withsay's own hooks"),
    (r"\bclaude\s+plugins?\s+(install|add|enable)\b", "installing a plugin into your own Claude Code"),
    (r"(>|>>|\btee\b|\bcp\b|\bmv\b|\brm\b|\bln\b|\bsed\s+-i|\bmkdir\b|\btouch\b)[^;&|]*" + home,
     "writing into ~/.claude or ~/.codex"),
]
# An inline scratch HOME (for example `HOME="$(mktemp -d)" withsay init`) is the safe way to try these.
if re.search(r"(^|\s)HOME=", cmd):
    rules = rules[3:]
for pattern, why in rules:
    if re.search(pattern, cmd):
        print(f"Blocked by .claude/hooks/guard-bash.py: {why}. "
              "Use a scratch HOME as CONTRIBUTING.md describes.", file=sys.stderr)
        sys.exit(2)
sys.exit(0)
