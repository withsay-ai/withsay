"""Tests for the first-receipt timer, the lab block and the usability scorer.

    python3 -m unittest scripts/usability/test_usability.py        (from the repository root)
    WITHSAY_BIN=/path/to/withsay python3 -m unittest ...           (also runs the page's commands once)

Every participant row below is SYNTHETIC: invented here to exercise the scorer, with codes that start with SYNTHETIC.
No real participant, session or result exists in this repository.
"""
import json
import os
import re
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[1]
sys.path.insert(0, str(HERE))
import first_receipt_timer as timer  # noqa: E402
import lab_block  # noqa: E402
import score  # noqa: E402

PAGE = timer.PAGE.read_text()
CLI = timer.CLI_PAGE.read_text()
QUESTIONS = REPO / "docs/usability/QUESTIONS.md"
KEY = score.read_key(QUESTIONS.read_text())
HEADER = ",".join(score.FIELDS)


def sheet(rows):
    d = tempfile.mkdtemp()
    p = Path(d) / "sheet.csv"
    p.write_text(HEADER + "\n" + "".join(r + "\n" for r in rows))
    return p


def s1(who, start, end, done="yes", errors=0, help_="no"):
    return f"{who},1,first_receipt,{start},{end},{done},{errors},{help_},,"


class Scorer(unittest.TestCase):
    def test_empty_sheet_has_no_rate(self):
        rows, bad = score.load(sheet([]), KEY)
        d = score.score(rows, KEY, 300)
        self.assertEqual((rows, bad), ([], []))
        self.assertEqual(d["study1"]["n"], 0)
        self.assertIsNone(d["study1"]["within_limit"])
        self.assertIsNone(d["study2"]["correct"])
        self.assertIn("no rows, no rate", score.render(d))

    def test_synthetic_study1(self):
        rows, bad = score.load(sheet([
            s1("SYNTHETIC-01", "2026-01-01T10:00:00Z", "2026-01-01T10:03:00Z"),                # 180 s
            s1("SYNTHETIC-02", "2026-01-01T11:00:00Z", "2026-01-01T11:05:00Z", help_="yes"),   # 300 s, asked for help
            s1("SYNTHETIC-03", "2026-01-01T12:00:00Z", "2026-01-01T12:05:01Z", errors=2),      # 301 s
            s1("SYNTHETIC-04", "2026-01-01T13:00:00Z", "", done="no", errors=1),               # stopped
        ]), KEY)
        self.assertEqual(bad, [])
        a = score.score(rows, KEY, 300)["study1"]
        self.assertEqual(a["n"], 4)
        self.assertEqual(a["completed"], {"count": 3, "of": 4, "percent": 75.0})
        self.assertEqual(a["within_limit"], {"count": 2, "of": 4, "percent": 50.0})
        self.assertEqual(a["within_limit_no_help"], {"count": 1, "of": 4, "percent": 25.0})
        self.assertEqual(a["median_seconds_of_completed"], 300)
        self.assertEqual(a["n_completed"], 3)
        self.assertEqual(a["participants_with_errors"], 2)
        self.assertEqual(score.score(rows, KEY, 179)["study1"]["within_limit"]["count"], 0)

    def test_even_median_and_shares_are_cut_not_rounded_up(self):
        rows, _ = score.load(sheet([
            s1("SYNTHETIC-01", "2026-01-01T10:00:00Z", "2026-01-01T10:01:00Z"),
            s1("SYNTHETIC-02", "2026-01-01T10:00:00Z", "2026-01-01T10:02:00Z"),
            s1("SYNTHETIC-03", "2026-01-01T10:00:00Z", "", done="no"),
        ]), KEY)
        a = score.score(rows, KEY, 300)["study1"]
        self.assertEqual(a["median_seconds_of_completed"], 90)
        self.assertEqual(a["completed"]["percent"], 66.6)  # 2 of 3 is 66.66...; not 66.7
        self.assertIn("2 of 3 (66.6%)", score.render(score.score(rows, KEY, 300)))

    def test_synthetic_study2(self):
        wrong = next(c for c in "ABCD" if c != KEY["Q01"])
        rows, bad = score.load(sheet([
            f"SYNTHETIC-11,2,Q01,,,,0,,{KEY['Q01']},",
            f"SYNTHETIC-11,2,Q02,,,,0,,{KEY['Q02']},",
            f"SYNTHETIC-12,2,Q01,,,,0,,{wrong},",
            f"SYNTHETIC-12,2,Q02,,,,0,,,",  # declined: counts as not correct
        ]), KEY)
        self.assertEqual(bad, [])
        b = score.score(rows, KEY, 300)["study2"]
        self.assertEqual((b["n"], b["items_scored"], b["unanswered"]), (2, 4, 1))
        self.assertEqual(b["correct"], {"count": 2, "of": 4, "percent": 50.0})
        self.assertEqual(b["per_item"]["Q01"], {"count": 1, "of": 2, "percent": 50.0})

    def test_invalid_rows_are_reported_with_line_numbers(self):
        _, bad = score.load(sheet([
            "SYNTHETIC-01,3,first_receipt,,,yes,0,no,,",                                       # study
            "SYNTHETIC-02,1,Q01,,,yes,0,no,,",                                                 # task of the other study
            "SYNTHETIC-03,1,first_receipt,2026-01-01T10:05:00Z,2026-01-01T10:00:00Z,yes,0,no,,",  # end before start
            "SYNTHETIC-04,1,first_receipt,,,yes,0,no,,",                                       # completed, no times
            "SYNTHETIC-05,1,first_receipt,not-a-time,,no,0,no,,",
            "SYNTHETIC-06,2,Q01,,,,0,,AB,",                                                    # two letters
            "SYNTHETIC-07,1,first_receipt,,,maybe,x,perhaps,,",
        ]), KEY)
        lines = {int(re.match(r"line (\d+)", b).group(1)) for b in bad}
        self.assertEqual(lines, {2, 3, 4, 5, 6, 7, 8})

    def test_duplicate_row_and_bad_header(self):
        _, bad = score.load(sheet([s1("SYNTHETIC-01", "", "", done="no")] * 2), KEY)
        self.assertTrue(any("second row" in b for b in bad))
        p = Path(tempfile.mkdtemp()) / "x.csv"
        p.write_text("participant,study\n")
        self.assertIn("header", score.load(p, KEY)[1][0])

    def test_command_line(self):
        p = sheet([s1("SYNTHETIC-01", "2026-01-01T10:00:00Z", "2026-01-01T10:01:00Z")])
        r = subprocess.run([sys.executable, str(HERE / "score.py"), "--sheet", str(p), "--json"], capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(json.loads(r.stdout)["study1"]["within_limit"]["count"], 1)
        bad = sheet(["SYNTHETIC-01,9,x,,,,,,,"])
        r = subprocess.run([sys.executable, str(HERE / "score.py"), "--sheet", str(bad)], capture_output=True, text=True)
        self.assertEqual(r.returncode, 2)


class Materials(unittest.TestCase):
    def test_repository_sheet_is_empty_with_headers(self):
        text = (REPO / "docs/usability/SHEET.csv").read_text()
        self.assertEqual(text, HEADER + "\n")
        r = subprocess.run([sys.executable, str(HERE / "score.py")], capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("n = 0", r.stdout)

    def test_every_item_has_four_options_and_a_key_inside_them(self):
        body = QUESTIONS.read_text().split("## Answer key")[0]
        items = re.findall(r"\*\*(Q\d\d)\. .*?\*\*\n((?:[A-D]\. .*\n){4})", body)
        self.assertEqual(sorted(i for i, _ in items), sorted(KEY))
        self.assertEqual(len(KEY), 10)
        self.assertTrue(all(v in "ABCD" and len(v) == 1 for v in KEY.values()))

    def test_stimulus_a_is_the_receipt_block_on_the_page(self):
        stim = re.search(r"## Stimulus A.*?```text\n(.*?)```", QUESTIONS.read_text(), re.S).group(1)
        self.assertIn(stim, PAGE)

    def test_stimulus_b_is_the_story_of_the_pinned_lineage_fixture(self):
        d = json.loads((REPO / "spec/lineage/fixtures/claim-struck.json").read_text())
        stim = re.search(r"## Stimulus B.*?```text\n(.*?)```", QUESTIONS.read_text(), re.S).group(1).splitlines()
        self.assertEqual(stim[0], "status: " + d["statement"])
        self.assertEqual([re.sub(r"^\d+\. ", "", ln) for ln in stim[1:]], [s["text"] for s in d["story"]])

    def test_new_prose_avoids_the_listed_words_and_icons(self):
        # the words are built from pieces so that this file does not hold them
        words = ["for" + "gotten", "deleted " + "everywhere", "cle" + "an", "sa" + "fe", "compl" + "iant", "compl" + "iance",
                 "go" + "ne", "era" + "sed", "pur" + "ged", "remo" + "ved", "pas" + "sed"]
        regs = ["gd" + "pr", "hi" + "paa", "cc" + "pa", "so" + "x"]
        files = [timer.PAGE, HERE / "first_receipt_timer.py", HERE / "lab_block.py", HERE / "score.py", Path(__file__)]
        files += sorted((REPO / "docs/usability").iterdir())
        for f in files:
            text = f.read_text()
            for w in words:
                self.assertIsNone(re.search(rf"\b{w}\b", text, re.I), f"{f.name} holds {w!r}")
            self.assertFalse(any(0x2190 <= ord(c) <= 0x2bff or ord(c) >= 0x1f000 for c in text), f"{f.name} holds an icon")
            self.assertIsNone(re.search(r"\b(%s)\b" % "|".join(regs), text, re.I), f"{f.name} names a regulation")
        self.assertNotRegex(PAGE, r"(?i)\bminutes?\b")  # the page names no duration


class Timer(unittest.TestCase):
    def test_the_page_holds_and_is_parsed(self):
        self.assertEqual(timer.problems(PAGE, CLI), [])
        steps = timer.number(timer.parse_page(PAGE))
        self.assertGreaterEqual(len(steps), 5)
        self.assertEqual([s["run"] for s in steps].count(False), 1)  # the install block is listed, not run
        self.assertEqual([s["n"] for s in steps], sorted(s["n"] for s in steps))
        self.assertEqual([s["expect"] for s in steps].count(2), 1)  # the one contradicted check
        subs = [w.split()[1] for s in steps for c in s["commands"] for w in [c] if c.startswith("withsay ")]
        self.assertIn("check", subs)

    def test_check_mode_exits_zero(self):
        r = subprocess.run([sys.executable, str(HERE / "first_receipt_timer.py"), "--check"], capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)

    def test_drift_is_caught(self):
        self.assertTrue(timer.problems(PAGE.replace("withsay verify", "withsay frobnicate"), CLI))        # no such section
        self.assertTrue(timer.problems(PAGE.replace("withsay verify", "curl http://example.invalid"), CLI))  # not allowed
        self.assertTrue(timer.problems(PAGE.replace("first-receipt", "other"), CLI))                      # no tagged block
        self.assertTrue(timer.problems(PAGE.replace("## 4. ", "## Four. "), CLI))                         # numbering
        self.assertTrue(timer.problems(PAGE.replace("withsay verify", "withsay verify \\"), CLI))         # continuation
        for bad in ["withsay verify; withsay check x", "withsay verify | cat", "withsay verify $(echo x)", "echo x > /tmp/x",
                    "echo x > ../x", "cd ..", "cd /", "git clone ~/x", "withsay verify &"]:
            self.assertTrue(timer.unsafe(bad), bad)
            self.assertTrue(timer.problems(PAGE.replace("withsay verify", bad, 1), CLI), bad)
        for good in ["cd work", "echo hello > README", "git remote add origin ../origin.git", 'export WITHSAY_HOME="$PWD/h"']:
            self.assertIsNone(timer.unsafe(good), good)

    def test_dropping_the_expected_exit_fails_the_run(self):
        binary = os.environ.get("WITHSAY_BIN")
        if not binary:
            self.skipTest("WITHSAY_BIN is not set")
        steps = timer.number(timer.parse_page(PAGE))
        for s in steps:
            s["expect"] = 0
        report, _ = timer.run(steps, Path(binary).resolve())
        self.assertFalse(all(r["ok"] for r in report))

    def test_run_with_a_built_binary(self):
        binary = os.environ.get("WITHSAY_BIN")
        if not binary:
            self.skipTest("WITHSAY_BIN is not set")
        out = Path(tempfile.mkdtemp()) / "run.json"
        r = subprocess.run([sys.executable, str(HERE / "first_receipt_timer.py"), "--bin", binary, "--out", str(out)],
                           capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        d = json.loads(out.read_text())
        self.assertTrue(d["ok"])
        self.assertEqual(d["scope"]["kind"], "automated, no participant")
        self.assertTrue(d["scope"]["not_established"])
        self.assertRegex(d["receipt"]["id"], r"^r_\d+$")
        self.assertEqual(d["receipt"]["verdict"], "CONTRADICTED")
        self.assertEqual(len(d["steps"]), len(timer.parse_page(PAGE)))
        self.assertEqual([s["ran"] for s in d["steps"]].count(False), 1)
        self.assertEqual(d["steps"][0]["n"], 1)  # keyed to the page's heading numbers, install first
        # task time is kept apart from the install: the install step holds no seconds and the total is the rest
        self.assertNotIn("seconds", d["steps"][0])
        self.assertAlmostEqual(d["total_seconds"], sum(s["seconds"] for s in d["steps"][1:]), places=3)
        self.assertNotIn(os.path.expanduser("~"), out.read_text())  # no home directory in the report


# The commands of the proposed lab, written the way the page's tag grammar allows: relative paths, one block per exit code.
LAB_PAGE = """## 1. Install

```sh first-receipt not-run
cargo install --path crates/withsay-cli
```

## 2. Run

```sh first-receipt
git init -q --bare origin.git
git clone -q origin.git work && cd work

echo hello > README
withsay init --harness none
```

```sh first-receipt exit=2
withsay check "pushed to origin/main"
```

```sh
echo untagged
```

```sh first-receipt
git push -q origin main
withsay verify
```
"""

LAB_BLOCK = """(
  set -eu
  lab=$(mktemp -d)
  export WITHSAY_HOME="$lab/home" WITHSAY_KEY_DIR="$lab/keys"
  cd "$lab"
  git init -q --bare origin.git
  git clone -q origin.git work
  cd work
  echo hello > README
  withsay init --harness none
  rc=0
  withsay check "pushed to origin/main" || rc=$?
  test "$rc" = 2
  git push -q origin main
  withsay verify
  echo "Disposable folder $lab"
)
"""


class LabBlock(unittest.TestCase):
    def cli(self, *argv):
        return subprocess.run([sys.executable, str(HERE / "lab_block.py"), *argv], capture_output=True, text=True)

    def doc(self, body):
        p = Path(tempfile.mkdtemp()) / "README.md"
        p.write_text(f"# x\n\n{body}\nafter\n", encoding="utf-8")
        return p

    def marked(self, inner):
        return self.doc(f"{lab_block.START}\n{inner}{lab_block.END}\n")

    def test_emit(self):
        self.assertEqual(lab_block.emit(LAB_PAGE, CLI), LAB_BLOCK)

    def test_emit_of_the_page_on_disk(self):
        r = self.cli("--emit")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout, lab_block.emit(PAGE, CLI))
        self.assertIn('test "$rc" = 2\n', r.stdout)
        self.assertNotIn("cargo install", r.stdout)
        self.assertEqual(subprocess.run(["sh", "-n", "-c", r.stdout]).returncode, 0)

    def test_emit_refuses_a_page_the_timer_refuses(self):
        with self.assertRaisesRegex(ValueError, "allowed set"):
            lab_block.emit(LAB_PAGE.replace("withsay verify", "curl http://example.invalid"), CLI)

    def test_check_equal(self):
        block = self.cli("--emit").stdout
        for inner in (f"```sh\n{block}```\n", f"\n```sh\n{block}```\n\n", block):
            r = self.cli("--check", str(self.marked(inner)))
            self.assertEqual(r.returncode, 0, r.stderr)

    def test_check_different(self):
        block = self.cli("--emit").stdout
        for other in (block.replace("set -eu", "set -e"), block.replace("  set -eu\n", ""), block + "echo more\n", ""):
            r = self.cli("--check", str(self.marked(f"```sh\n{other}```\n")))
            self.assertEqual(r.returncode, 1, other)
            self.assertIn("differs", r.stderr)

    def test_check_markers_missing_or_repeated(self):
        block = self.cli("--emit").stdout
        start, end = lab_block.START, lab_block.END
        pair = f"{start}\n{block}{end}\n"
        for body in (block, f"{start}\n{block}", f"{block}{end}\n", f"{end}\n{block}{start}\n", pair + pair):
            r = self.cli("--check", str(self.doc(body)))
            self.assertEqual(r.returncode, 1, body)
            self.assertIn("marker", r.stderr)

    def test_check_unreadable_file(self):
        self.assertEqual(self.cli("--check", "/nonexistent/README.md").returncode, 1)

    def stub(self):
        b = Path(tempfile.mkdtemp()) / "withsay"
        b.write_text("#!/bin/sh\nexit 0\n", encoding="utf-8")
        b.chmod(0o755)
        return b

    def test_run_twice_from_two_directories_in_scratch_homes(self):
        log = Path(tempfile.mkdtemp()) / "log"
        line = f'echo "$PWD|$HOME|$WITHSAY_SYSTEM_CONFIG|$(mktemp -d)" >> "{log}"\n'
        self.assertEqual(lab_block.run(line, self.stub()), [])
        first, second = [ln.split("|") for ln in log.read_text().splitlines()]
        self.assertNotEqual(first[0], second[0])
        for cwd, home, system, lab in (first, second):
            self.assertNotEqual(home, os.environ.get("HOME"))
            self.assertFalse(Path(system).exists())
            self.assertEqual(Path(lab).parent, Path(home).parent)  # the block's own folder is inside the run's scratch
            self.assertFalse(Path(home).parent.exists())  # and goes with it

    def test_run_reports_a_failing_block(self):
        bad = lab_block.run("echo why; exit 3\n", self.stub())
        self.assertEqual(len(bad), 2)
        self.assertIn("exit 3", bad[0])
        self.assertIn("why", bad[0])

    def test_run_reports_an_entry_in_the_scratch_home(self):
        for name in (".claude", ".codex", ".config"):
            bad = lab_block.run(f'mkdir "$HOME/{name}"\n', self.stub())
            self.assertEqual(len(bad), 2, bad)
            self.assertIn(name, bad[0])

    def test_run_needs_a_binary(self):
        env = {k: v for k, v in os.environ.items() if k != "WITHSAY_BIN"}
        r = subprocess.run([sys.executable, str(HERE / "lab_block.py"), "--run"], capture_output=True, text=True, env=env)
        self.assertEqual(r.returncode, 64, r.stderr)

    def test_run_with_a_built_binary(self):
        binary = os.environ.get("WITHSAY_BIN")
        if not binary:
            self.skipTest("WITHSAY_BIN is not set")
        r = self.cli("--run", "--bin", binary)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)


if __name__ == "__main__":
    unittest.main()
