"""Checks of results.py and of the `live run` column of docs/site/scripts/compat.py. Run: python3 -m unittest discover tools/live-stores"""

import importlib.util
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]


def load(path: Path, name: str):
    spec = importlib.util.spec_from_file_location(name, path)
    mod = importlib.util.module_from_spec(spec)
    sys.modules[name] = mod
    spec.loader.exec_module(mod)
    return mod


JUNIT = """<testsuites><testsuite>
<testcase name="a"/><testcase name="b"><failure message="x"/></testcase>
<testcase name="c"><skipped message="not run; set X"/></testcase>
</testsuite></testsuites>"""
ONLY_SKIPPED = '<testsuites><testsuite><testcase name="c"><skipped message="not run; set X"/></testcase></testsuite></testsuites>'


class Results(unittest.TestCase):
    def setUp(self) -> None:
        self.dir = Path(tempfile.mkdtemp())
        self.results = load(HERE / "results.py", "live_results")
        self.compat = load(ROOT / "docs/site/scripts/compat.py", "live_compat")

    def junit(self, text: str) -> Path:
        p = self.dir / "j.xml"
        p.write_text(text)
        return p

    def test_counts_and_outcome(self) -> None:
        got = self.results.count(self.junit(JUNIT))
        self.assertEqual((got["held"], got["failed"], got["skipped"], got["outcome"]), (1, 1, 1, "failed"))
        self.assertEqual(got["skip_reasons"], ["not run; set X"])

    def test_nothing_run_is_not_run(self) -> None:
        got = self.results.count(self.junit(ONLY_SKIPPED))
        self.assertEqual((got["held"], got["outcome"]), (0, "not run"))

    def write_results(self, entries: list[dict]) -> Path:
        p = self.dir / "live-results.json"
        p.write_text(json.dumps({"schema": "withsay.live-results/1", "date": "2026-12-12", "entries": entries}))
        return p

    def row(self, rows: list[dict], pid: str) -> str:
        return next(r["live_run"] for r in rows if r["id"] == pid)

    def test_column_without_a_file_reads_not_run(self) -> None:
        rows = self.compat.live_rows(self.dir / "absent.json")
        self.assertEqual({r["live_run"] for r in rows}, {"not run"})

    def test_column_with_a_file(self) -> None:
        entry = {"language": "python", "provider_version": "1.2.3", "held": 4, "failed": 0, "skipped": 0, "outcome": "held"}
        p = self.write_results([
            {**entry, "provider": "pgvector", "kind": "live"},
            {**entry, "provider": "mem0-oss", "kind": "double"},
            {**entry, "provider": "graphiti", "kind": "live", "held": 0, "skipped": 4, "outcome": "not run"},
        ])
        rows = self.compat.live_rows(p)
        self.assertIn("held (python, 2026-12-12, provider version 1.2.3): 4 held, 0 failed, 0 skipped", self.row(rows, "pgvector"))
        self.assertTrue(self.row(rows, "mem0-oss").startswith("stand-in only, not a provider run"))
        self.assertEqual(self.row(rows, "graphiti"), "not run")
        self.assertEqual(self.row(rows, "mem0-platform"), "not run")

    def test_cli_merge_then_compat(self) -> None:
        j = self.junit(JUNIT)
        entry = subprocess.run(
            [sys.executable, str(HERE / "results.py"), "entry", "--provider", "pgvector", "--language", "python",
             "--kind", "live", "--provider-version", "9", "--junit", str(j)],
            check=True, capture_output=True, text=True).stdout
        (self.dir / "e.json").write_text(entry)
        out = self.dir / "merged.json"
        subprocess.run([sys.executable, str(HERE / "results.py"), "merge", "--where", "a test", "--date", "2026-12-12",
                        "--out", str(out), str(self.dir / "e.json")], check=True)
        merged = json.loads(out.read_text())
        self.assertEqual(merged["scope"]["where"], "a test")
        self.assertTrue(merged["not_established"])
        self.assertIn("failed (python, 2026-12-12, provider version 9)", self.row(self.compat.live_rows(out), "pgvector"))


if __name__ == "__main__":
    unittest.main()
