#!/usr/bin/env python3
"""The audit pack against a throwaway repository with one submodule. Needs git and sh; no network.

    python3 scripts/audit/test_audit_pack.py
"""
import io
import os
import shutil
import subprocess
import sys
import tarfile
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
FILES = "core.txt docs/design/contract.md scripts/audit/make_pack.sh scripts/audit/check_pack.py"
DIRS = "docs/audit vectors"


class AuditPack(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.tmp = Path(temp.name).resolve()
        config = self.tmp / "gitconfig"
        config.write_text("")
        self.env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}
        self.env.update(GIT_CONFIG_GLOBAL=str(config), GIT_CONFIG_SYSTEM=str(config))
        self.env.update(GIT_AUTHOR_NAME="t", GIT_AUTHOR_EMAIL="t@example.invalid")
        self.env.update(GIT_COMMITTER_NAME="t", GIT_COMMITTER_EMAIL="t@example.invalid")
        self.env.update(WITHSAY_AUDIT_FILES=FILES, WITHSAY_AUDIT_DIRS=DIRS)

        origin = self.tmp / "docs-origin"
        self.write(origin / "design/contract.md", "contract\n")
        self.write(origin / "audit/SCOPE.md", "scope\n")
        self.commit(origin, init=True)

        self.repo = self.tmp / "core"
        self.write(self.repo / ".gitattributes", "* text=auto eol=lf\n")
        self.write(self.repo / "core.txt", "core\n")
        self.write(self.repo / "vectors/one.json", "{}\n")
        self.write(self.repo / "vectors/two.json", "[]\n")
        (self.repo / "scripts/audit").mkdir(parents=True)
        for name in ("make_pack.sh", "check_pack.py"):
            shutil.copy(HERE / name, self.repo / "scripts/audit" / name)
        self.commit(self.repo, init=True)
        self.git(self.repo, "-c", "protocol.file.allow=always", "submodule", "add", origin.as_uri(), "docs")
        self.commit(self.repo)

    def write(self, path, text):
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(text.encode())

    def git(self, repo, *args):
        return subprocess.run(
            ["git", "-C", str(repo), *args], env=self.env, check=True, capture_output=True, text=True
        ).stdout.strip()

    def commit(self, repo, init=False):
        if init:
            self.git(repo, "init", "-q")
        self.git(repo, "add", "-A")
        self.git(repo, "commit", "-qm", "c")

    def pack(self, name="a.tar", *flags):
        script = self.repo / "scripts/audit/make_pack.sh"
        return subprocess.run(
            ["sh", str(script), *flags, str(self.tmp / name)], env=self.env, capture_output=True, text=True
        )

    def check(self, name, *flags):
        script = self.repo / "scripts/audit/check_pack.py"
        return subprocess.run(
            [sys.executable, str(script), str(self.tmp / name), *flags],
            cwd=self.repo, env=self.env, capture_output=True, text=True,
        )

    def manifest(self, name):
        with tarfile.open(self.tmp / name) as tar:
            return tar.extractfile("MANIFEST.sha256").read().decode()

    def assert_refused(self, *names):
        done = self.pack("refused.tar")
        self.assertEqual(done.returncode, 1, done.stdout + done.stderr)
        for name in names:
            self.assertIn(name, done.stderr)
        self.assertFalse((self.tmp / "refused.tar").exists())

    def test_clean_tree_packs_identically_twice_and_passes(self):
        for name in ("a.tar", "b.tar"):
            done = self.pack(name)
            self.assertEqual(done.returncode, 0, done.stderr)
        self.assertEqual((self.tmp / "a.tar").read_bytes(), (self.tmp / "b.tar").read_bytes())
        text = self.manifest("a.tar")
        self.assertIn(f"# revision: {self.git(self.repo, 'rev-parse', 'HEAD')}\n", text)
        self.assertIn(f"# submodule docs: {self.git(self.repo, 'rev-parse', 'HEAD:docs')}\n", text)
        self.assertNotIn("non-release", text)
        done = self.check("a.tar", "--tree", str(self.repo), "--rev")
        self.assertEqual(done.returncode, 0, done.stdout)

    def test_changed_core_file_is_refused(self):
        self.write(self.repo / "core.txt", "changed\n")
        self.assert_refused("core.txt")

    def test_changed_docs_file_is_refused_though_tar_and_checkout_agree(self):
        self.write(self.repo / "docs/design/contract.md", "changed\n")
        self.assert_refused("docs/design/contract.md")
        done = self.pack("dev.tar", "--dev")
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertIn("# pack: non-release\n", self.manifest("dev.tar"))
        self.assertIn("# differs: docs/design/contract.md\n", self.manifest("dev.tar"))
        self.assertEqual(self.check("dev.tar", "--tree", str(self.repo)).returncode, 0)
        done = self.check("dev.tar", "--rev")
        self.assertEqual(done.returncode, 1, done.stdout)
        self.assertIn("docs/design/contract.md", done.stdout)

    def test_clean_docs_checkout_at_the_wrong_commit_is_refused(self):
        self.write(self.repo / "docs/unrelated.md", "not a member\n")
        self.commit(self.repo / "docs")
        self.assert_refused("docs")

    def test_missing_docs_checkout_is_refused(self):
        self.git(self.repo, "submodule", "deinit", "--force", "docs")
        self.assert_refused("docs")

    def test_listed_missing_member_is_refused(self):
        (self.repo / "core.txt").unlink()
        self.assert_refused("core.txt")

    def test_member_deleted_from_a_listed_directory_is_refused(self):
        (self.repo / "vectors/two.json").unlink()
        self.assert_refused("vectors/two.json")

    def test_file_added_to_a_listed_directory_is_refused(self):
        self.write(self.repo / "docs/audit/new.md", "not committed\n")
        self.assert_refused("docs/audit/new.md")

    def test_line_endings_are_not_normalised_away(self):
        self.write(self.repo / "core.txt", "core\r\n")
        self.assert_refused("core.txt")

    def test_rev_rejects_a_manifest_that_misstates_the_commits(self):
        self.assertEqual(self.pack().returncode, 0)
        head = self.git(self.repo, "rev-parse", "HEAD")
        pin = self.git(self.repo, "rev-parse", "HEAD:docs")
        self.write(self.repo / "docs/unrelated.md", "another commit\n")
        self.commit(self.repo / "docs")
        other = self.git(self.repo / "docs", "rev-parse", "HEAD")
        for old, new in ((head, "0" * 40), (head, "--all"), (pin, other), (pin, "0" * 40)):
            with tarfile.open(self.tmp / "a.tar") as src, tarfile.open(self.tmp / "forged.tar", "w") as dst:
                for member in src:
                    data = src.extractfile(member).read()
                    if member.name == "MANIFEST.sha256":
                        data = data.replace(old.encode(), new.encode())
                        member.size = len(data)
                    dst.addfile(member, io.BytesIO(data))
            done = self.check("forged.tar", "--rev")
            self.assertEqual(done.returncode, 1, f"{new}: {done.stdout}{done.stderr}")


if __name__ == "__main__":
    unittest.main()
