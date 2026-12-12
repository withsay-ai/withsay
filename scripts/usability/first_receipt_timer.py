#!/usr/bin/env python3
"""Run the first-receipt page's commands with a built binary and time them.

    WITHSAY_BIN=/path/to/withsay python3 scripts/usability/first_receipt_timer.py [--out FILE]
    python3 scripts/usability/first_receipt_timer.py --check        # reads the page only; needs no binary

The page (docs/site/content/docs/first-receipt.mdx) is the source of the commands: every fenced block whose info
string holds the word `first-receipt` is a step, and `exit=N` on that string is the exit code the page says the last
command ends with (default 0). `not-run` on that string lists the block in the report without running it (the install
step). Commands run one line at a time in one shell, in a new temporary home, so an `export` or `cd` in one block holds
for the next, as it does in a terminal.

What keeps a run local: HOME, the config, key and hook directories and the git configuration all point into the
temporary directory, and the GitHub API address points at a closed local port. The page check allows only the commands
in ALLOWED and refuses `;`, pipes, command substitution, absolute and home paths, and a `cd` that leaves the directory.
It is a check on this page, not a sandbox for other text.

The report says what ran: `scope: automated, no participant`. Seconds are wall-clock on this machine for one run.
"""
import argparse
import hashlib
import json
import os
import platform
import re
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
PAGE = REPO / "docs/site/content/docs/first-receipt.mdx"
CLI_PAGE = REPO / "docs/site/content/docs/cli.mdx"
ALLOWED = {"withsay", "git", "mkdir", "cd", "echo", "export", "cargo"}
FENCE = re.compile(r"^```(\S*)\s*(.*)$")
MARK = "__WS_RC__"


def parse_page(text):
    """Steps in page order: {title, expect, commands} for each fenced block tagged first-receipt."""
    steps, title, in_block, tagged, buf, info = [], "", False, False, [], ""
    for line in text.splitlines():
        m = re.match(r"^## (.*)$", line)
        if m and not in_block:
            title = m.group(1).strip()
        f = FENCE.match(line)
        if f and not in_block:
            in_block, buf, info = True, [], f.group(2)
            tagged = "first-receipt" in info.split()
        elif line.startswith("```") and in_block:
            if tagged:
                e = re.search(r"\bexit=(\d+)\b", info)
                steps.append({"title": title, "expect": int(e.group(1)) if e else 0, "commands": buf,
                              "run": "not-run" not in info.split()})
            in_block = False
        elif in_block:
            buf.append(line)
    return steps


def unsafe(cmd):
    """Why one command line could leave the temporary directory or do more than one thing, or None."""
    if re.search(r"[;|`]|\$\(|(?<!&)&(?!&)", cmd):
        return "no ';', pipe, backtick, command substitution or background job"
    words = cmd.replace(">", " > ").split()
    for i, w in enumerate(words):
        if w.startswith(("/", "~")):
            return "no absolute or home path"
        if w == "cd" and (len(words) < i + 2 or not re.fullmatch(r"[\w-][\w.-]*", words[i + 1])):
            return "cd goes to one named directory below the current one"
        if w == ">" and (i + 1 >= len(words) or ".." in words[i + 1]):
            return "a redirect writes below the current directory"
    return None


def problems(text, cli_text):
    """What is wrong with the page as a source of commands. Empty when it holds."""
    out, steps = [], parse_page(text)
    if not steps:
        out.append("no fenced block is tagged first-receipt")
    nums = [int(n) for n in re.findall(r"^## (\d+)\. ", text, re.M)]
    if nums != list(range(1, len(nums) + 1)):
        out.append(f"numbered headings are not 1..N in order: {nums}")
    subs = set(re.findall(r"^## `withsay ([a-z-]+)`", cli_text, re.M))
    for s in steps:
        if not re.match(r"^\d+\. ", s["title"]):
            out.append(f"a tagged block sits under an unnumbered heading: {s['title']!r}")
        cmds = [c for c in s["commands"] if c.strip()]
        if not cmds:
            out.append(f"an empty tagged block under {s['title']!r}")
        for c in cmds:
            if c.rstrip().endswith("\\") or "<<" in c:
                out.append(f"one line must be one command (no continuation, no heredoc): {c!r}")
            if unsafe(c):
                out.append(f"{unsafe(c)}: {c!r}")
            for part in re.split(r"&&", c):
                words = part.split()
                if not words or words[0] not in ALLOWED:
                    out.append(f"command not in the allowed set {sorted(ALLOWED)}: {part.strip()!r}")
                elif words[0] == "withsay":
                    sub = next((w for w in words[1:] if not w.startswith("-")), None)
                    if sub is not None and sub not in subs:
                        out.append(f"withsay {sub} has no section in cli.mdx")
    return out


def scrubbed_env(tmp, bindir):
    env = {k: v for k, v in os.environ.items() if not k.startswith(("WITHSAY_", "GIT_", "CLAUDE_", "CODEX_"))}
    home = tmp / "home"
    home.mkdir()
    (tmp / "gitconfig").write_text("")
    env.update(
        PATH=f"{bindir}{os.pathsep}{env.get('PATH', os.defpath)}", HOME=str(home), XDG_CONFIG_HOME=str(home / ".config"),
        CLAUDE_CONFIG_DIR=str(home / ".claude"), CODEX_HOME=str(home / ".codex"),
        WITHSAY_SYSTEM_CONFIG=str(tmp / "absent/config.toml"), WITHSAY_GITHUB_API="http://127.0.0.1:9",
        GIT_CONFIG_GLOBAL=str(tmp / "gitconfig"), GIT_CONFIG_SYSTEM=str(tmp / "gitconfig"), GIT_CONFIG_NOSYSTEM="1",
        GIT_AUTHOR_NAME="example", GIT_AUTHOR_EMAIL="example@example.invalid",
        GIT_COMMITTER_NAME="example", GIT_COMMITTER_EMAIL="example@example.invalid", NO_COLOR="1",
    )
    return env


def run_command(sh, cmd):
    """Send one line to the shell; return (exit, seconds, output lines)."""
    t0 = time.monotonic()
    sh.stdin.write(f"{cmd}\nprintf '\\n{MARK} %s\\n' \"$?\"\n")
    sh.stdin.flush()
    lines = []
    while True:
        line = sh.stdout.readline()
        if line == "":
            return None, time.monotonic() - t0, lines  # the shell ended
        m = re.match(rf"^{MARK} (\d+)$", line.rstrip("\n"))
        if m:
            if lines and lines[-1] == "":
                lines.pop()
            return int(m.group(1)), time.monotonic() - t0, lines
        lines.append(line.rstrip("\n"))


def number(steps):
    """Add `n` (the page's heading number) and `block` (position under that heading) to each step."""
    seen = {}
    for s in steps:
        n, _, title = s["title"].partition(". ")
        seen[n] = seen.get(n, 0) + 1
        s.update(n=int(n), block=seen[n], name=title)
    return steps


def run(steps, binary):
    tmp = Path(os.path.realpath(tempfile.mkdtemp(prefix="first-receipt-")))
    try:
        bindir = tmp / "bin"
        bindir.mkdir()
        (bindir / "withsay").symlink_to(binary)
        env = scrubbed_env(tmp, bindir)
        sh = subprocess.Popen(["sh"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                              env=env, cwd=tmp, text=True)
        report, receipt = [], None
        for s in steps:
            cmds = [c for c in s["commands"] if c.strip()]
            if not s["run"]:
                report.append({"n": s["n"], "block": s["block"], "title": s["name"], "ran": False, "ok": True,
                               "reason": "not run: the binary is given already built", "commands": [{"command": c} for c in cmds]})
                continue
            rows, ok = [], True
            for i, c in enumerate(cmds):
                want = s["expect"] if i == len(cmds) - 1 else 0
                code, secs, out = run_command(sh, c)
                text = "\n".join(out).replace(str(tmp), "<tmp>")
                m = re.search(r"^RECEIPT (r_\d+)\b.*\n(.*)\n", text + "\n", re.M)
                if m and receipt is None:
                    verdict = re.search(r"\b(VERIFIED|CONTRADICTED|UNVERIFIABLE|STALE)\b\s*$", text, re.M)
                    receipt = {"id": m.group(1), "claim": m.group(2), "verdict": verdict.group(1) if verdict else None}
                good = code == want
                ok = ok and good
                rows.append({"command": c, "exit": code, "expected_exit": want, "seconds": round(secs, 4),
                             "ok": good, "output_head": text.splitlines()[:12]})
                if code is None:
                    break
            report.append({"n": s["n"], "block": s["block"], "title": s["name"], "ran": True, "ok": ok, "seconds": round(sum(r["seconds"] for r in rows), 4),
                           "commands": rows})
            if not ok:
                break
        sh.stdin.close()
        sh.stdout.close()
        sh.wait(timeout=10)
        return report, receipt
    finally:
        shutil.rmtree(tmp, ignore_errors=True)


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--check", action="store_true", help="check the page only; run nothing")
    ap.add_argument("--page", default=str(PAGE))
    ap.add_argument("--cli-page", default=str(CLI_PAGE))
    ap.add_argument("--bin", default=os.environ.get("WITHSAY_BIN"), help="built withsay binary (default $WITHSAY_BIN)")
    ap.add_argument("--out", default="first-receipt-run.json")
    a = ap.parse_args(argv)
    text = Path(a.page).read_text()
    bad = problems(text, Path(a.cli_page).read_text())
    for b in bad:
        print(f"first-receipt page: {b}", file=sys.stderr)
    if bad:
        return 1
    steps = number(parse_page(text))
    if a.check:
        print(f"first-receipt page holds: {len(steps)} tagged blocks ({sum(not s['run'] for s in steps)} not run), {sum(len([c for c in s['commands'] if c.strip()]) for s in steps)} commands")
        return 0
    if not a.bin or not os.access(a.bin, os.X_OK):
        print("set WITHSAY_BIN (or --bin) to a built withsay binary", file=sys.stderr)
        return 64
    binary = Path(a.bin).resolve()
    report, receipt = run(steps, binary)
    ver = subprocess.run([str(binary), "--version"], capture_output=True, text=True).stdout.strip()
    ok = len(report) == len(steps) and all(r["ok"] for r in report) and receipt is not None
    doc = {
        "schema": "withsay-first-receipt-run/1",
        "scope": {
            "kind": "automated, no participant",
            "ran": f"{platform.system()} {platform.machine()}, {os.cpu_count()} cpus, python {platform.python_version()}, one run",
            "binary": {"version": ver, "sha256": hashlib.sha256(binary.read_bytes()).hexdigest()},
            "page_sha256": hashlib.sha256(text.encode()).hexdigest(),
            "not_established": [
                "how long a person takes",
                "whether a first-time reader reaches a receipt",
                "the install step, which is listed and not run: the binary was already built",
                "any run on another machine, another binary or another release",
            ],
        },
        "steps": report,
        "total_seconds": round(sum(r.get("seconds", 0) for r in report), 4),
        "receipt": receipt,
        "ok": ok,
    }
    Path(a.out).write_text(json.dumps(doc, indent=2) + "\n")
    for r in report:
        secs = f"{r['seconds']:8.3f} s" if r["ran"] else "  not run"
        print(f"step {r['n']}.{r['block']}  {secs}  {'ok  ' if r['ok'] else 'FAIL'}  {r['title']}")
    print(f"total {doc['total_seconds']:.3f} s (wall clock, this machine, one run); receipt {receipt and receipt['id']}; wrote {a.out}")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
