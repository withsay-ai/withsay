"""Tests of scripts/versions.py. Run: python3 -m unittest scripts/test_versions.py  (standard library only).

Each test that changes a label does it in a scratch copy of the files the script reads; the repository is not touched.
"""

import contextlib
import io
import json
import re
import shutil
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import versions  # noqa: E402

REPO = versions.REPO
POLICY = REPO / "versions.policy.json"


def run(*argv):
    out, err = io.StringIO(), io.StringIO()
    with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
        code = versions.main(list(argv))
    return code, out.getvalue(), err.getvalue()


class Scratch(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.tmp, True)
        for g in versions.SOURCE_GLOBS:
            for f in REPO.glob(g):
                dst = self.tmp / f.relative_to(REPO)
                dst.parent.mkdir(parents=True, exist_ok=True)
                shutil.copy(f, dst)
        shutil.copy(POLICY, self.tmp / "versions.policy.json")

    def edit(self, rel, old, new):
        p = self.tmp / rel
        s = p.read_text(encoding="utf-8")
        self.assertIn(old, s)
        p.write_text(s.replace(old, new, 1), encoding="utf-8")

    def check(self, *extra):
        return run("--root", str(self.tmp), "--check", *extra)


class Today(unittest.TestCase):
    def test_policy_holds_on_this_tree(self):
        code, out, _ = run("--check")
        self.assertEqual(code, 0, out)
        self.assertIn("status: descriptive", out)

    def test_policy_records_the_labels_as_they_are(self):
        pol = json.loads(POLICY.read_text(encoding="utf-8"))
        self.assertEqual(pol["status"], "descriptive")
        self.assertEqual(pol["labels"]["workspace.version"], "0.1.0")
        self.assertEqual(pol["labels"]["python.package"], "0.4.0")
        self.assertEqual(pol["labels"]["typescript.package"], "0.4.0")
        self.assertEqual(pol["labels"]["protocol.daemon"], "1")
        self.assertEqual(pol["labels"]["roadmap.last"], "v0.11")

    def test_table_without_policy_exits_zero(self):
        code, out, _ = run()
        self.assertEqual(code, 0)
        self.assertIn("workspace.version", out)

    def test_every_crate_is_read(self):
        n = len(list((REPO / "crates").glob("*/Cargo.toml")))
        labels = versions.read_labels(REPO)
        self.assertEqual(len([k for k in labels if k.startswith("crate.") and k != "crate.xtask"]), n)


class Drift(Scratch):
    def test_unchanged_copy_holds(self):
        self.assertEqual(self.check()[0], 0)

    def test_workspace_version_moved_without_the_policy(self):
        self.edit("Cargo.toml", 'version = "0.1.0"', 'version = "0.1.1"')
        code, out, _ = self.check()
        self.assertEqual(code, 1)
        self.assertIn("workspace.version", out)

    def test_python_module_and_package_disagree(self):
        self.edit("clients/python/src/withsay/__init__.py", '__version__ = "0.4.0"', '__version__ = "0.4.1"')
        code, out, _ = self.check()
        self.assertEqual(code, 1)
        self.assertIn("python.module", out)
        self.assertIn("labels that name one thing differ", out)

    def test_protocol_in_a_client_disagrees(self):
        self.edit("clients/typescript/src/proto.ts", "export const PROTOCOL = 1", "export const PROTOCOL = 2")
        code, out, _ = self.check()
        self.assertEqual(code, 1)
        self.assertIn("protocol.typescript", out)

    def test_readme_table_disagrees_with_the_manifest(self):
        self.edit("REFERENCE.md", "| Python client | `0.4.0`", "| Python client | `0.5.0`")
        code, out, _ = self.check()
        self.assertEqual(code, 1)
        self.assertIn("readme.python", out)

    def test_new_roadmap_row_is_a_difference(self):
        self.edit("REFERENCE.md", "| v0.11 |", "| v0.12 |")
        code, out, _ = self.check()
        self.assertEqual(code, 1)
        self.assertIn("roadmap.last", out)

    def test_policy_alone_reports_but_does_not_fail(self):
        self.edit("Cargo.toml", 'version = "0.1.0"', 'version = "0.1.1"')
        code, out, _ = run("--root", str(self.tmp), "--policy", str(self.tmp / "versions.policy.json"))
        self.assertEqual(code, 0)
        self.assertIn("differs:", out)

    def test_label_missing_from_the_policy(self):
        pol = json.loads(POLICY.read_text(encoding="utf-8"))
        del pol["labels"]["python.module"]
        (self.tmp / "versions.policy.json").write_text(json.dumps(pol), encoding="utf-8")
        code, out, _ = self.check()
        self.assertEqual(code, 1)
        self.assertIn("python.module", out)
        self.assertIn("is not in the policy", out)

    def test_policy_names_a_label_not_in_the_tree(self):
        pol = json.loads(POLICY.read_text(encoding="utf-8"))
        pol["labels"]["python.extra"] = "9"
        (self.tmp / "versions.policy.json").write_text(json.dumps(pol), encoding="utf-8")
        self.assertEqual(self.check()[0], 1)

    def test_unreadable_source_exits_two(self):
        (self.tmp / "clients/typescript/src/proto.ts").unlink()
        code, _, err = self.check()
        self.assertEqual(code, 2)
        self.assertIn("proto.ts", err)

    def test_pattern_that_no_longer_matches_exits_two(self):
        self.edit("crates/withsay-cli/src/engine.rs", '"protocol": 1', '"proto": 1')
        self.assertEqual(self.check()[0], 2)

    def test_missing_policy_exits_two(self):
        (self.tmp / "versions.policy.json").unlink()
        self.assertEqual(self.check()[0], 2)


class Live(Scratch):
    def test_health_reply_that_agrees(self):
        f = self.tmp / "health.json"
        f.write_text(json.dumps({"result": {"version": "0.1.0", "protocol": 1}}), encoding="utf-8")
        self.assertEqual(self.check("--health", str(f))[0], 0)

    def test_health_reply_with_another_protocol(self):
        f = self.tmp / "health.json"
        f.write_text(json.dumps({"version": "0.1.0", "protocol": 2}), encoding="utf-8")
        code, out, _ = self.check("--health", str(f))
        self.assertEqual(code, 1)
        self.assertIn("health.protocol", out)

    def test_health_reply_without_members(self):
        f = self.tmp / "health.json"
        f.write_text("{}", encoding="utf-8")
        self.assertEqual(self.check("--health", str(f))[0], 2)

    def test_binary_version_that_disagrees(self):
        b = self.tmp / "fake"
        b.write_text("#!/bin/sh\necho 'withsay 0.2.0'\n", encoding="utf-8")
        b.chmod(0o755)
        code, out, _ = self.check("--bin", str(b))
        self.assertEqual(code, 1)
        self.assertIn("binary.version", out)

    def test_binary_version_that_agrees(self):
        b = self.tmp / "fake"
        b.write_text("#!/bin/sh\necho 'withsay 0.1.0'\n", encoding="utf-8")
        b.chmod(0o755)
        self.assertEqual(self.check("--bin", str(b))[0], 0)


class Wording(unittest.TestCase):
    BANNED = re.compile(
        r"\b(forgotten|deleted everywhere|clean|safe|compliant|compliance|gone|erased|purged|removed|passed)\b", re.I
    )

    def test_new_files_use_none_of_the_banned_words(self):
        paths = [REPO / "scripts/versions.py", REPO / "scripts/test_versions.py", POLICY,
                 REPO / "docs/design/versioning.md", REPO / "docs/site/content/docs/versions.mdx",
                 REPO / ".github/workflows/versions.yml"]
        for p in paths:
            text = p.read_text(encoding="utf-8")
            if p.name == "test_versions.py":  # this file names the words once, in the pattern above
                text = text.replace(self.BANNED.pattern, "")
                text = re.sub(r"BANNED = re\.compile\(.*?\n    \)", "", text, flags=re.S)
            self.assertIsNone(self.BANNED.search(text), p.name)
            self.assertFalse(re.search(r"[^\x00-\x7f]", text), f"non-ASCII character in {p.name}")


if __name__ == "__main__":
    unittest.main()
