#!/usr/bin/env python3
"""PostToolUse on Edit/Write: format the Rust file that was just changed (uses rustfmt.toml)."""
import json
import shutil
import subprocess
import sys

try:
    path = json.load(sys.stdin).get("tool_input", {}).get("file_path", "")
except Exception:
    sys.exit(0)
if path.endswith(".rs") and shutil.which("rustfmt"):
    subprocess.run(["rustfmt", "--edition", "2024", path], capture_output=True)
sys.exit(0)
