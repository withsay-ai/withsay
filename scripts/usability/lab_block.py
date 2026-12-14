#!/usr/bin/env python3
"""The first-receipt lab as one shell block, built from the fences of the first-receipt page.

    python3 scripts/usability/lab_block.py --emit         print the block
    python3 scripts/usability/lab_block.py --check FILE   the text between the lab markers in FILE is that block
    WITHSAY_BIN=/path/to/withsay python3 scripts/usability/lab_block.py --run    run the block twice

The commands are those of first_receipt_timer.py: fences tagged `first-receipt`, without the `not-run` ones, and the
page must pass the same check. The block is one subshell under `set -eu`, in a new directory that holds its WITHSAY_HOME
and WITHSAY_KEY_DIR. A fence tagged `exit=N` must end with exit code N, and the block goes on. `a && b` is written as
two lines so that `set -e` stops at either.
"""
import argparse
import difflib
import os
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

import first_receipt_timer as timer

START = "<!-- lab:first-receipt:start -->"
END = "<!-- lab:first-receipt:end -->"


def emit(page_text, cli_text):
    """The block. ValueError when the page does not pass the timer's check."""
    bad = timer.problems(page_text, cli_text)
    if bad:
        raise ValueError("; ".join(bad))
    body = ["set -eu", "lab=$(mktemp -d)", 'export WITHSAY_HOME="$lab/home" WITHSAY_KEY_DIR="$lab/keys"', 'cd "$lab"']
    for step in timer.parse_page(page_text):
        if not step["run"]:
            continue
        cmds = [part for c in step["commands"] if c.strip() for part in re.split(r"\s*&&\s*", c.strip())]
        if step["expect"]:
            cmds[-1:] = ["rc=0", f"{cmds[-1]} || rc=$?", f'test "$rc" = {step["expect"]}']
        body += cmds
    body.append('echo "Disposable folder $lab"')
    return "".join(["(\n", *(f"  {line}\n" for line in body), ")\n"])


def check(doc, block):
    """Why the text between the markers in doc is not the block, or None. A code fence around it is not compared."""
    lines = doc.splitlines()
    starts = [i for i, line in enumerate(lines) if line.strip() == START]
    ends = [i for i, line in enumerate(lines) if line.strip() == END]
    if len(starts) != 1 or len(ends) != 1 or starts[0] > ends[0]:
        return f"needs exactly one {START} marker followed by one {END} marker"
    inner = "\n".join(lines[starts[0] + 1:ends[0]]).strip("\n").split("\n")
    if len(inner) > 1 and inner[0].startswith("```") and inner[-1] == "```":
        inner = inner[1:-1]
    want = block.splitlines()
    if inner == want:
        return None
    return "the block differs from --emit:\n" + "\n".join(difflib.unified_diff(inner, want, "file", "--emit", lineterm=""))


def run(block, binary):
    """Run the block twice, each from its own temporary directory; return what went wrong."""
    bad = []
    for n in (1, 2):
        tmp = Path(os.path.realpath(tempfile.mkdtemp(prefix="lab-block-")))
        try:
            (tmp / "bin").mkdir()
            (tmp / "bin/withsay").symlink_to(binary)
            (tmp / "cwd").mkdir()
            env = timer.scrubbed_env(tmp, tmp / "bin")
            env.update(WITHSAY_HOME=str(tmp / "withsay-home"), WITHSAY_KEY_DIR=str(tmp / "keys"), TMPDIR=str(tmp))
            # macOS `mktemp -d` ignores TMPDIR, so the block's folder is put in this run's directory by a shell function
            script = 'mktemp() { command mktemp -d "$TMPDIR/lab.XXXXXX"; }\n' + block
            r = subprocess.run(["sh", "-c", script], cwd=tmp / "cwd", env=env, stdin=subprocess.DEVNULL,
                               stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, timeout=120)
            if r.returncode != 0:
                tail = "\n".join(r.stdout.splitlines()[-12:])
                bad.append(f"run {n}: exit {r.returncode}\n{tail}")
            bad += [f"run {n}: the scratch home gained a {name} entry"
                    for name in (".claude", ".codex", ".config") if os.path.lexists(tmp / "home" / name)]
        finally:
            shutil.rmtree(tmp, ignore_errors=True)
    return bad


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    mode = ap.add_mutually_exclusive_group(required=True)
    mode.add_argument("--emit", action="store_true", help="print the block")
    mode.add_argument("--check", metavar="FILE", help="compare the block between the markers in FILE")
    mode.add_argument("--run", action="store_true", help="run the block twice with a built binary")
    ap.add_argument("--bin", default=os.environ.get("WITHSAY_BIN"), help="built withsay binary (default $WITHSAY_BIN)")
    a = ap.parse_args(argv)
    try:
        block = emit(timer.PAGE.read_text(encoding="utf-8"), timer.CLI_PAGE.read_text(encoding="utf-8"))
        doc = Path(a.check).read_text(encoding="utf-8") if a.check else ""
    except (OSError, ValueError) as e:
        print(f"lab block: {e}", file=sys.stderr)
        return 1
    if a.emit:
        print(block, end="")
        return 0
    if a.check:
        why = check(doc, block)
        if why:
            print(f"lab block: {a.check}: {why}", file=sys.stderr)
            return 1
        print(f"lab block: {a.check} holds the block of the page")
        return 0
    if not a.bin or not os.access(a.bin, os.X_OK):
        print("set WITHSAY_BIN (or --bin) to a built withsay binary", file=sys.stderr)
        return 64
    bad = run(block, Path(a.bin).resolve())
    for b in bad:
        print(f"lab block: {b}", file=sys.stderr)
    if bad:
        return 1
    print("lab block: ran twice; neither scratch home gained a .claude, .codex or .config entry")
    return 0


if __name__ == "__main__":
    sys.exit(main())
