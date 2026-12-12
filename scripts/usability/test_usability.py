"""Tests for the first-receipt timer and the usability scorer.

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
        files = [timer.PAGE, HERE / "first_receipt_timer.py", HERE / "score.py", Path(__file__)] + sorted((REPO / "docs/usability").iterdir())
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
        self.assertNotIn(os.path.expanduser("~"), out.read_text())  # no home directory in the report


if __name__ == "__main__":
    unittest.main()
