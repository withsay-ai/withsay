"""Tests for the release scripts, the installer and the workflow file.

Run: python3 -m unittest scripts/release/test_release.py   (from the repository root)

No test uses the network: the installer talks to a file server on 127.0.0.1 that the test starts, and the dry run
runs against stub `cargo`, `rustc` and `npm` programs. Nothing here builds a real release.
"""
import functools
import http.server
import io
import json
import os
import re
import shutil
import stat
import subprocess
import sys
import tarfile
import tempfile
import threading
import tomllib
import unittest
from contextlib import redirect_stdout
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
sys.path.insert(0, str(HERE))

import check_candidate  # noqa: E402
import notes  # noqa: E402
import releaselib  # noqa: E402
import sbom  # noqa: E402
import verify_manifest  # noqa: E402
import write_manifest  # noqa: E402

REV = "0123456789abcdef0123456789abcdef01234567"


def write(path, data=b"x"):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(data if isinstance(data, bytes) else data.encode())
    return path


def make_dist(d, tag="v9.9.9"):
    """A directory with one file of each kind the pipeline produces."""
    write(d / f"withsay-{tag}-aarch64-apple-darwin.tar.gz", b"binary one")
    write(d / f"withsay-{tag}-x86_64-unknown-linux-musl.tar.gz", b"binary two")
    write(d / "withsay-0.4.0-py3-none-any.whl", b"wheel")
    write(d / "withsay-0.4.0.tar.gz", b"sdist")
    write(d / "withsay-0.4.0.tgz", b"npm")


def run_manifest(d, tag="v9.9.9", skipped=()):
    args = [str(d), "--root", str(ROOT), "--revision", REV, "--build-time", "2026-01-02T03:04:05Z", "--tag", tag]
    for s in skipped:
        args += ["--skipped", s]
    with redirect_stdout(io.StringIO()):
        write_manifest.main(args)


class ClassifyTests(unittest.TestCase):
    def test_kinds(self):
        c = releaselib.classify
        self.assertEqual(c("withsay-v1.2.3-aarch64-apple-darwin.tar.gz"), ("binary", "aarch64-apple-darwin"))
        self.assertEqual(c("withsay-v1.2.3-rc-1-x86_64-unknown-linux-musl.tar.gz"), ("binary", "x86_64-unknown-linux-musl"))
        self.assertEqual(c("withsay-dry-run-x86_64-unknown-linux-gnu.tar.gz"), ("binary", "x86_64-unknown-linux-gnu"))
        self.assertEqual(c("withsay-0.4.0.tar.gz"), ("python-sdist", None))
        self.assertEqual(c("withsay-0.4.0-py3-none-any.whl"), ("python-wheel", None))
        self.assertEqual(c("withsay-0.4.0.tgz"), ("npm-tarball", None))
        self.assertEqual(c("withsay-0.4.0.tgz.sbom.json"), ("sbom", None))
        self.assertEqual(c("notes.txt"), ("other", None))


class ManifestTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.d = Path(self.tmp.name)
        make_dist(self.d)
        run_manifest(self.d, skipped=["typescript tarball: example reason"])

    def tearDown(self):
        self.tmp.cleanup()

    def manifest(self):
        return json.loads((self.d / "release-manifest.json").read_text())

    def test_fields(self):
        m = self.manifest()
        self.assertEqual(m["format"], "withsay-release-manifest/1")
        self.assertEqual((m["tag"], m["git_revision"], m["build_time"]), ("v9.9.9", REV, "2026-01-02T03:04:05Z"))
        self.assertEqual(len(m["artifacts"]), 5)
        for a in m["artifacts"]:
            self.assertEqual(a["size"], (self.d / a["name"]).stat().st_size)
            self.assertEqual(a["sha256"], releaselib.sha256_file(self.d / a["name"]))
        self.assertEqual({a["kind"] for a in m["artifacts"]}, {"binary", "python-wheel", "python-sdist", "npm-tarball"})

    def test_scope_and_not_established(self):
        m = self.manifest()
        self.assertEqual(m["scope"]["skipped"], ["typescript tarball: example reason"])
        self.assertEqual(m["scope"]["where"], "local dry run")
        self.assertTrue(m["scope"]["machine"])
        self.assertTrue(m["not_established"])
        self.assertEqual(set(m["labels"]), {"workspace_crates", "python_client", "typescript_client"})

    def test_labels_are_read_not_chosen(self):
        self.assertEqual(releaselib.labels(ROOT), self.manifest()["labels"])

    def test_sums_file_is_sha256sum_format(self):
        if shutil.which("shasum") is None and shutil.which("sha256sum") is None:
            self.skipTest("no sha256 tool")
        cmd = ["sha256sum", "-c"] if shutil.which("sha256sum") else ["shasum", "-a", "256", "-c"]
        r = subprocess.run(cmd + ["SHA256SUMS"], cwd=self.d, capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)

    def test_verify_accepts_what_was_written(self):
        problems, checked = verify_manifest.verify(self.d)
        self.assertEqual((problems, checked), ([], 5))

    def test_verify_reports_a_changed_file(self):
        (self.d / "withsay-0.4.0-py3-none-any.whl").write_bytes(b"wheel but different")
        problems, _ = verify_manifest.verify(self.d)
        self.assertTrue(any(p.startswith("MISMATCH withsay-0.4.0-py3-none-any.whl") for p in problems), problems)
        self.assertTrue(any("(against SHA256SUMS)" in p for p in problems), problems)

    def test_verify_reports_a_missing_file(self):
        (self.d / "withsay-0.4.0.tgz").unlink()
        problems, checked = verify_manifest.verify(self.d)
        self.assertIn("MISSING withsay-0.4.0.tgz", problems)
        self.assertEqual(checked, 4)

    def test_verify_reports_an_unlisted_file(self):
        write(self.d / "extra.bin")
        problems, _ = verify_manifest.verify(self.d)
        self.assertEqual(problems, ["UNLISTED extra.bin"])

    def test_verify_reports_a_line_missing_from_sums(self):
        sums = (self.d / "SHA256SUMS").read_text().splitlines()
        (self.d / "SHA256SUMS").write_text("\n".join(sums[1:]) + "\n")
        problems, _ = verify_manifest.verify(self.d)
        self.assertTrue(any(p.startswith("NOT IN SHA256SUMS") for p in problems), problems)

    def test_verify_cli_exit_codes(self):
        script = str(HERE / "verify_manifest.py")
        ok = subprocess.run([sys.executable, script, str(self.d)], capture_output=True, text=True)
        self.assertEqual(ok.returncode, 0)
        self.assertIn("5 files re-hashed, 0 problems", ok.stdout)
        write(self.d / "withsay-0.4.0.tgz", b"changed")
        bad = subprocess.run([sys.executable, script, str(self.d)], capture_output=True, text=True)
        self.assertEqual(bad.returncode, 1)
        self.assertIn("MISMATCH withsay-0.4.0.tgz", bad.stdout)

    def test_verify_without_manifest(self):
        (self.d / "release-manifest.json").unlink()
        problems, _ = verify_manifest.verify(self.d)
        self.assertTrue(problems[0].startswith("UNREADABLE release-manifest.json"))


class SbomTests(unittest.TestCase):
    def test_listings_from_the_real_lockfiles(self):
        with tempfile.TemporaryDirectory() as t:
            d = Path(t)
            make_dist(d)
            with redirect_stdout(io.StringIO()):
                sbom.main([str(d), "--root", str(ROOT), "--revision", REV])
            names = sorted(p.name for p in d.glob("*.sbom.json"))
            self.assertEqual(len(names), 5, names)
            cargo = json.loads((d / "withsay-v9.9.9-aarch64-apple-darwin.tar.gz.sbom.json").read_text())
            self.assertEqual(cargo["lockfile"], "Cargo.lock")
            self.assertEqual(cargo["git_revision"], REV)
            self.assertIn("not a reading of the artifact", cargo["scope"])
            self.assertTrue(cargo["not_established"])
            by_name = {p["name"]: p for p in cargo["packages"]}
            self.assertIn("withsay-cli", by_name)
            self.assertIsNone(by_name["withsay-cli"]["checksum"])
            self.assertTrue(any(p["checksum"] for p in cargo["packages"]))
            self.assertEqual(json.loads((d / "withsay-0.4.0.tgz.sbom.json").read_text())["lockfile"], "package-lock.json")
            self.assertEqual(json.loads((d / "withsay-0.4.0.tar.gz.sbom.json").read_text())["lockfile"], "uv.lock")

    def test_a_listing_is_not_listed_again(self):
        with tempfile.TemporaryDirectory() as t:
            d = Path(t)
            make_dist(d)
            for _ in range(2):
                with redirect_stdout(io.StringIO()):
                    sbom.main([str(d), "--root", str(ROOT), "--revision", REV])
            self.assertEqual(len(list(d.glob("*.sbom.json"))), 5)

    def test_npm_and_toml_shapes(self):
        with tempfile.TemporaryDirectory() as t:
            d = Path(t)
            write(d / "package-lock.json", json.dumps({"packages": {
                "": {"name": "root", "version": "1.0.0"},
                "node_modules/a": {"version": "1.1.0", "resolved": "https://example.invalid/a", "integrity": "sha512-x"},
                "node_modules/a/node_modules/@s/b": {"version": "2.0.0"},
            }}))
            write(d / "uv.lock", '[[package]]\nname = "p"\nversion = "3.0"\nsource = { registry = "https://example.invalid" }\n')
            self.assertEqual(
                list(sbom.packages(d / "package-lock.json")),
                [("a", "1.1.0", "https://example.invalid/a", "sha512-x"), ("@s/b", "2.0.0", None, None)],
            )
            self.assertEqual(list(sbom.packages(d / "uv.lock")), [("p", "3.0", "registry=https://example.invalid", None)])


class _Quiet(http.server.SimpleHTTPRequestHandler):
    def log_message(self, *a):
        pass


class InstallerTests(unittest.TestCase):
    TAG = "v9.9.9"
    TARGET = "x86_64-unknown-linux-musl"

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        t = Path(self.tmp.name)
        self.site, self.prefix, self.home = t / "site", t / "prefix", t / "home"
        self.site.mkdir()
        self.home.mkdir()
        self.server = http.server.ThreadingHTTPServer(
            ("127.0.0.1", 0), functools.partial(_Quiet, directory=str(self.site))
        )
        threading.Thread(target=self.server.serve_forever, daemon=True).start()
        self.base = f"http://127.0.0.1:{self.server.server_address[1]}"
        self.publish(self.TARGET)

    def tearDown(self):
        self.server.shutdown()
        self.server.server_close()
        self.tmp.cleanup()

    def publish(self, target):
        """Put an archive and a SHA256SUMS for it in the served directory."""
        name = f"withsay-{self.TAG}-{target}"
        stage = Path(self.tmp.name) / "stage" / name
        write(stage / "withsay", "#!/bin/sh\necho stand-in\n")
        os.chmod(stage / "withsay", 0o755)
        arc = self.site / f"{name}.tar.gz"
        with tarfile.open(arc, "w:gz") as tf:
            tf.add(stage, arcname=name)
        (self.site / "SHA256SUMS").write_text(f"{releaselib.sha256_file(arc)}  {arc.name}\n")
        return arc

    def install(self, *args, path=None):
        env = {**os.environ, "HOME": str(self.home)}
        if path:
            env["PATH"] = f"{path}{os.pathsep}{env['PATH']}"
        return subprocess.run(
            ["sh", str(ROOT / "install.sh"), "--base-url", self.base, "--prefix", str(self.prefix), *args],
            capture_output=True, text=True, env=env,
        )

    def test_installs_after_checking_the_archive(self):
        r = self.install("--version", self.TAG, "--target", self.TARGET)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("checked withsay-v9.9.9-x86_64-unknown-linux-musl.tar.gz against SHA256SUMS", r.stdout)
        exe = self.prefix / "bin" / "withsay"
        self.assertTrue(os.access(exe, os.X_OK))
        self.assertEqual(subprocess.run([str(exe)], capture_output=True, text=True).stdout.strip(), "stand-in")

    def test_refuses_without_a_version(self):
        r = self.install()
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("a version is required", r.stderr)
        self.assertFalse((self.prefix / "bin").exists())

    def test_refuses_a_changed_archive(self):
        arc = self.site / f"withsay-{self.TAG}-{self.TARGET}.tar.gz"
        arc.write_bytes(arc.read_bytes() + b"tampered")
        r = self.install("--version", self.TAG, "--target", self.TARGET)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("checksum mismatch", r.stderr)
        self.assertFalse((self.prefix / "bin" / "withsay").exists())

    def test_refuses_an_archive_that_sums_does_not_list(self):
        (self.site / "SHA256SUMS").write_text("0" * 64 + "  some-other-file.tar.gz\n")
        r = self.install("--version", self.TAG, "--target", self.TARGET)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("lists no archive", r.stderr)
        self.assertFalse((self.prefix / "bin" / "withsay").exists())

    def test_refuses_when_sums_is_missing(self):
        (self.site / "SHA256SUMS").unlink()
        r = self.install("--version", self.TAG, "--target", self.TARGET)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("could not fetch", r.stderr)

    def test_print_only_touches_nothing_and_needs_no_server(self):
        self.server.shutdown()
        r = self.install("--print-only", "--version", "9.9.9", "--target", self.TARGET)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("version:   v9.9.9", r.stdout)
        self.assertIn(f"withsay-v9.9.9-{self.TARGET}.tar.gz", r.stdout)
        self.assertFalse(self.prefix.exists())

    def test_falls_back_to_the_glibc_archive_when_musl_is_not_listed(self):
        self.publish("x86_64-unknown-linux-gnu")
        stubs = Path(self.tmp.name) / "stubs"
        write(stubs / "uname", '#!/bin/sh\ncase "$1" in -s) echo Linux;; -m) echo x86_64;; esac\n')
        os.chmod(stubs / "uname", 0o755)
        r = self.install("--version", self.TAG, path=str(stubs))
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("withsay-v9.9.9-x86_64-unknown-linux-gnu.tar.gz", r.stdout)

    def test_refuses_a_version_with_odd_characters(self):
        r = self.install("--version", "v1/../x", "--target", self.TARGET)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("characters a tag does not use", r.stderr)


class DryRunTests(unittest.TestCase):
    """Runs dry_run.sh with stub cargo, rustc and npm, so the plumbing is checked without a build."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        t = Path(self.tmp.name)
        self.stubs, self.target = t / "stubs", t / "target"
        write(self.stubs / "rustc", "#!/bin/sh\necho 'host: x86_64-unknown-linux-gnu'\n")
        write(
            self.stubs / "cargo",
            '#!/bin/sh\nmkdir -p "$CARGO_TARGET_DIR/release" && echo stub > "$CARGO_TARGET_DIR/release/withsay"\n',
        )
        write(self.stubs / "npm", "#!/bin/sh\nexit 0\n")
        for s in ("rustc", "cargo", "npm"):
            os.chmod(self.stubs / s, 0o755)
        self.env = {**os.environ, "PATH": f"{self.stubs}{os.pathsep}{os.environ['PATH']}", "CARGO_TARGET_DIR": str(self.target)}

    def tearDown(self):
        self.tmp.cleanup()

    def test_writes_a_manifest_that_verifies(self):
        out = Path(self.tmp.name) / "out"
        r = subprocess.run(["sh", str(HERE / "dry_run.sh"), "--out", str(out)], capture_output=True, text=True, env=self.env)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        m = json.loads((out / "release-manifest.json").read_text())
        binary = [a for a in m["artifacts"] if a["kind"] == "binary"]
        self.assertEqual([a["name"] for a in binary], ["withsay-dry-run-x86_64-unknown-linux-gnu.tar.gz"])
        self.assertIsNone(m["tag"])
        self.assertEqual(m["scope"]["where"], "local dry run")
        self.assertTrue(any("other than" in s for s in m["scope"]["skipped"]))
        with tarfile.open(out / binary[0]["name"]) as tf:
            self.assertEqual(
                {n.rsplit("/", 1)[-1] for n in tf.getnames()},
                {"withsay-dry-run-x86_64-unknown-linux-gnu", "withsay", "LICENSE", "NOTICE"},
            )
        self.assertIn("0 problems", r.stdout)
        self.assertIn("nothing was uploaded, signed or published", r.stdout)

    def test_refuses_a_directory_that_has_files(self):
        out = Path(self.tmp.name) / "full"
        write(out / "keep.txt")
        r = subprocess.run(["sh", str(HERE / "dry_run.sh"), "--out", str(out)], capture_output=True, text=True, env=self.env)
        self.assertEqual(r.returncode, 2)
        self.assertEqual([p.name for p in out.iterdir()], ["keep.txt"])


def head_of_root():
    return subprocess.run(["git", "-C", str(ROOT), "rev-parse", "HEAD"], capture_output=True, text=True, check=True).stdout.strip()


CHECK_IDS = ["protected_delivery", "F01", "F02"]


class GateTests(unittest.TestCase):
    """check_candidate.py: only a decision about exactly these files, made after them, lets the publish jobs run."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        t = Path(self.tmp.name)
        self.dist = t / "dist"
        make_dist(self.dist)
        with redirect_stdout(io.StringIO()):
            write_manifest.main([str(self.dist), "--root", str(ROOT), "--revision", head_of_root(),
                                 "--build-time", "2026-01-02T03:04:05Z", "--tag", "v9.9.9"])
        self.profile = write(t / "profile.json", json.dumps({"profile": "p/1", "checks": [{"id": i} for i in CHECK_IDS]}))
        self.candidate_file = t / "candidate.json"
        self.decision_file = t / "release-decision.json"
        self.assertEqual(self.cli("--write-candidate", self.candidate_file)[0], 0)
        self.decision = {
            "candidate": json.loads(self.candidate_file.read_text()),
            "integrity": "pass",
            # protocol 2 stays blocked by design; unchanged is what lets it through
            "compatibility": {"decision": "blocked", "unchanged": True},
            "supported_use": {"profile": "p/1", "decision": "pass", "checks": [{"id": i, "decision": "pass"} for i in CHECK_IDS]},
            "made_at": "2026-01-03T00:00:00+00:00",
        }

    def tearDown(self):
        self.tmp.cleanup()

    def cli(self, *args):
        argv = ["--dist", str(self.dist), "--root", str(ROOT), "--profile", str(self.profile), *map(str, args)]
        with redirect_stdout(io.StringIO()) as out:
            code = check_candidate.main(argv)
        return code, out.getvalue()

    def gate(self):
        self.decision_file.write_text(json.dumps(self.decision))
        return self.cli("--decision", self.decision_file)

    def blocked(self, expect):
        code, out = self.gate()
        self.assertEqual(code, 1, out)
        self.assertIn(expect, out)

    def test_candidate_is_what_the_bench_reads(self):
        c = self.decision["candidate"]
        self.assertEqual(set(c), {"core", "docs", "examples", "bench", "artifacts", "built_at"})
        for key in ("core", "docs", "examples", "bench"):
            self.assertRegex(c[key], r"^[0-9a-f]{40}$")
        self.assertEqual(c["core"], head_of_root())
        self.assertEqual(len(c["artifacts"]), 5)
        self.assertEqual(c["built_at"], "2026-01-02T03:04:05Z")

    def test_a_matching_decision_passes(self):
        code, out = self.gate()
        self.assertEqual(code, 0, out)

    def test_another_revision_blocks(self):
        for key in ("core", "docs", "examples", "bench"):
            with self.subTest(key):
                good = self.decision["candidate"][key]
                self.decision["candidate"][key] = "f" * 40
                self.blocked(f"candidate.{key}")
                self.decision["candidate"][key] = good

    def test_another_build_time_blocks(self):
        # the bench times its runs against this value, so an earlier one must not get through
        self.decision["candidate"]["built_at"] = "2020-01-01T00:00:00Z"
        self.blocked("candidate.built_at")

    def test_artifact_digests_must_match_both_ways(self):
        arts = self.decision["candidate"]["artifacts"]
        name = sorted(arts)[0]
        good = arts[name]
        for label, change in (("differs", lambda: arts.update({name: "0" * 64})), ("absent", lambda: arts.pop(name)),
                              ("extra", lambda: arts.update({"other.tgz": "0" * 64}))):
            with self.subTest(label):
                change()
                self.blocked("candidate.artifacts")
                arts.pop("other.tgz", None)
                arts[name] = good

    def test_a_file_changed_after_the_manifest_blocks(self):
        (self.dist / "withsay-0.4.0.tgz").write_bytes(b"another npm")
        self.blocked("MISMATCH")

    def test_a_manifest_for_another_commit_blocks(self):
        run_manifest(self.dist)  # REV is not the commit of ROOT
        self.blocked("another commit")

    def test_each_of_the_three_decisions_can_block(self):
        cases = {
            "integrity": lambda d: d.update(integrity="invalid"),
            "compatibility": lambda d: d["compatibility"].update(unchanged=False),
            "supported_use.decision": lambda d: d["supported_use"].update(decision="blocked"),
            "supported_use.profile": lambda d: d["supported_use"].update(profile="p/2"),
        }
        for expect, change in cases.items():
            with self.subTest(expect):
                good = json.loads(json.dumps(self.decision))
                change(self.decision)
                self.blocked(expect)
                self.decision = good

    def test_a_skipped_or_missing_mandatory_check_blocks(self):
        checks = self.decision["supported_use"]["checks"]
        for decision in ("skipped", "blocked"):
            with self.subTest(decision):
                checks[1]["decision"] = decision
                self.blocked("F01")
        del checks[1]
        self.blocked("F01")

    def test_a_decision_older_than_the_candidate_blocks(self):
        self.decision["made_at"] = "2026-01-02T00:00:00+00:00"
        self.blocked("stale")

    def test_anything_unreadable_blocks(self):
        for text in ("", "not json", "[]", "{}"):
            with self.subTest(text):
                self.decision_file.write_text(text)
                self.assertEqual(self.cli("--decision", self.decision_file)[0], 1)
        for key in ("candidate", "integrity", "compatibility", "supported_use", "made_at"):
            with self.subTest(key):
                good = self.decision.pop(key)
                self.assertEqual(self.gate()[0], 1)
                self.decision[key] = good
        self.profile.unlink()
        self.assertEqual(self.gate()[0], 1)


class CompatibilityTests(unittest.TestCase):
    def test_the_manifest_states_what_a_release_needs(self):
        with tempfile.TemporaryDirectory() as tmp:
            d = Path(tmp)
            make_dist(d)
            run_manifest(d)
            m = json.loads((d / "release-manifest.json").read_text())
        project = tomllib.loads((ROOT / "clients/python/pyproject.toml").read_text())["project"]
        self.assertEqual(m["supported_combinations"]["python"], project["requires-python"])
        self.assertEqual(m["supported_combinations"]["python_frameworks"]["openai-agents"],
                         project["optional-dependencies"]["openai-agents"])
        self.assertNotIn("dev", m["supported_combinations"]["python_frameworks"])
        self.assertEqual(m["supported_combinations"]["rust_minimum"], "1.95")
        self.assertIn("https://withsay.ai/receipt/v0.1", m["receipt_readers"]["formats"])
        self.assertIn("spec/verifier/verify.mjs", " ".join(m["receipt_readers"]["readers"]))
        schema = re.search(r"UPDATE meta SET value = '(\d+)' WHERE key = 'schema'",
                           (ROOT / "crates/withsay-ledger/src/index.rs").read_text()).group(1)
        self.assertTrue(any(f"index schema {schema}" in c for c in m["migration_constraints"]))
        self.assertTrue(any("`unknown`" in c for c in m["migration_constraints"]))
        self.assertTrue(m["known_limits"])
        self.assertIn("version", m["previous_compatible_release"])


def stub(path, body):
    write(path, "#!/bin/sh\n" + body)
    path.chmod(0o755)
    return path


@unittest.skipIf(os.name == "nt", "POSIX shell scripts")
class ScriptTests(unittest.TestCase):
    """clean_install.sh and rollback_rehearsal.sh refuse a binary that does not do what they ask. Stubs, no build."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.t = Path(self.tmp.name)
        self.root = self.t / "root"
        write(self.root / ".withsay/log/entries.jsonl", "one\n")
        self.env = dict(os.environ, WITHSAY_KEY_DIR=str(self.t / "keys"), TMPDIR=str(self.t))
        # records an entry in the journal of the directory it runs in, as `check` does; `verify` accepts
        self.writes = stub(self.t / "writes", 'case "$1" in check) echo more >> .withsay/log/entries.jsonl; exit 3 ;; esac\n')
        self.silent = stub(self.t / "silent", 'case "$1" in check) exit 3 ;; esac\n')

    def tearDown(self):
        self.tmp.cleanup()

    def sh(self, script, *args, **env):
        return subprocess.run(["sh", str(HERE / script), *map(str, args)], capture_output=True, text=True,
                              env={**self.env, **env}, timeout=60)

    def test_rehearsal_writes_to_copies_only(self):
        r = self.sh("rollback_rehearsal.sh", self.writes, self.writes, self.root)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual((self.root / ".withsay/log/entries.jsonl").read_text(), "one\n")

    def test_rehearsal_fails_when_the_new_binary_records_nothing(self):
        r = self.sh("rollback_rehearsal.sh", self.silent, self.writes, self.root)
        self.assertNotEqual(r.returncode, 0, r.stdout)

    def test_rehearsal_needs_a_journal_and_a_key_directory(self):
        self.assertEqual(self.sh("rollback_rehearsal.sh", self.writes, self.writes, self.t).returncode, 2)
        self.assertEqual(self.sh("rollback_rehearsal.sh", self.writes, self.writes, self.root, WITHSAY_KEY_DIR="").returncode, 2)

    def test_install_check_fails_on_a_binary_that_accepts_a_tampered_ledger(self):
        r = self.sh("clean_install.sh", self.writes, self.t / "no.whl", self.t / "no.tgz")
        self.assertNotEqual(r.returncode, 0, r.stdout)
        self.assertIn("tampered", r.stdout + r.stderr)

    def test_install_check_usage(self):
        self.assertEqual(self.sh("clean_install.sh", self.writes).returncode, 2)


class NotesTests(unittest.TestCase):
    LOG = "# Changelog\n\n## 0.2.0 (2027-01-01)\n\nnew\n\n## 0.1.0 (2026-12-13)\n\nfirst\n"

    def test_takes_only_the_section_of_the_tag(self):
        self.assertEqual(notes.section("v0.2.0", self.LOG, "0.2.0"), "new\n")
        self.assertEqual(notes.section("v0.1.0", self.LOG, "0.1.0"), "first\n")

    def test_refuses_a_tag_that_is_not_the_workspace_version(self):
        with self.assertRaisesRegex(ValueError, "not v0.2.0"):
            notes.section("v0.1.0", self.LOG, "0.2.0")

    def test_refuses_a_version_without_a_section(self):
        with self.assertRaisesRegex(ValueError, "no section"):
            notes.section("v0.3.0", self.LOG, "0.3.0")

    def test_this_repository_has_notes_for_its_version(self):
        version = releaselib.labels(ROOT)["workspace_crates"]
        self.assertTrue(notes.section(f"v{version}", (ROOT / "CHANGELOG.md").read_text(), version))


class WorkflowTests(unittest.TestCase):
    PATH = ROOT / ".github/workflows/release.yml"

    @classmethod
    def setUpClass(cls):
        cls.text = cls.PATH.read_text()
        try:
            import yaml
        except ImportError:
            cls.doc = None
            return
        cls.doc = yaml.load(cls.text, Loader=yaml.BaseLoader)

    def need_yaml(self):
        if self.doc is None:
            self.skipTest("PyYAML is not installed")

    def test_parses_and_runs_on_tags_only(self):
        self.need_yaml()
        on = self.doc.get("on", self.doc.get(True))
        self.assertEqual(on, {"push": {"tags": ["v*"]}})
        self.assertEqual(self.doc["permissions"], {"contents": "read"})

    def test_jobs(self):
        self.need_yaml()
        self.assertEqual(
            set(self.doc["jobs"]),
            {"binaries", "python", "typescript", "assemble", "candidate", "gate", "release", "sign",
             "publish-crates", "publish-pypi", "publish-npm"},
        )
        targets = {m["target"] for m in self.doc["jobs"]["binaries"]["strategy"]["matrix"]["include"]}
        self.assertEqual(targets, {"aarch64-apple-darwin", "x86_64-apple-darwin", "x86_64-unknown-linux", "aarch64-unknown-linux"})

    def test_each_registry_job_is_off_until_its_variable_is_set(self):
        self.need_yaml()
        for job, var in (("publish-crates", "PUBLISH_CRATES"), ("publish-pypi", "PUBLISH_PYPI"), ("publish-npm", "PUBLISH_NPM")):
            self.assertEqual(self.doc["jobs"][job]["if"], "${{ vars.%s == 'true' }}" % var)
            self.assertEqual(self.doc["jobs"][job]["needs"], "gate")

    def test_signing_and_publishing_wait_for_the_gate(self):
        self.need_yaml()
        jobs = self.doc["jobs"]
        self.assertEqual(jobs["candidate"]["needs"], "assemble")
        self.assertEqual(jobs["gate"]["needs"], "candidate")
        self.assertEqual(jobs["sign"]["needs"], ["release", "gate"])
        self.assertNotIn("if", jobs["gate"])
        # a status function in a job condition would run it after a failed gate
        self.assertNotRegex(self.text, r"(always|failure|cancelled)\(\)|continue-on-error")

    def test_the_decision_reaches_the_shell_as_data(self):
        lines = [line.strip() for line in self.text.splitlines() if "vars.RELEASE_DECISION }}" in line]
        self.assertEqual(lines, ["DECISION: ${{ vars.RELEASE_DECISION }}"])

    def test_no_secret_was_added(self):
        self.assertEqual(set(re.findall(r"secrets\.(\w+)", self.text)),
                         {"RELEASE_GPG_PRIVATE_KEY", "RELEASE_GPG_PASSPHRASE", "CARGO_REGISTRY_TOKEN", "PYPI_API_TOKEN", "NPM_TOKEN"})

    def test_signing_steps_need_an_identity(self):
        self.need_yaml()
        steps = self.doc["jobs"]["sign"]["steps"]
        self.assertEqual(steps[0]["id"], "identity")
        for s in steps[1:]:
            self.assertEqual(s["if"], "steps.identity.outputs.present == 'true'")

    def test_only_the_release_jobs_write(self):
        self.need_yaml()
        writers = {j for j, v in self.doc["jobs"].items() if v.get("permissions", {}).get("contents") == "write"}
        self.assertEqual(writers, {"release", "sign"})

    def test_every_action_is_pinned_to_a_ref(self):
        for use in re.findall(r"uses:\s*(\S+)", self.text):
            self.assertIn("@", use)

    def test_scripts_the_workflow_calls_exist(self):
        for script in set(re.findall(r"scripts/release/(\w+\.py)", self.text)):
            self.assertTrue((HERE / script).is_file(), script)


# The words and shapes the project's rules rule out of prose. Built from pieces so this file does not hold them.
BANNED = [a + b for a, b in [
    ("for", "gotten"), ("deleted ", "everywhere"), ("cle", "an"), ("sa", "fe"), ("compli", "ant"), ("compli", "ance"),
    ("go", "ne"), ("era", "sed"), ("pur", "ged"), ("remo", "ved"), ("pas", "sed"),
]]


class ProseTests(unittest.TestCase):
    FILES = [
        ".github/workflows/release.yml", "install.sh",
        "scripts/release/dry_run.sh", "scripts/release/releaselib.py", "scripts/release/sbom.py",
        "scripts/release/test_release.py", "scripts/release/notes.py", "scripts/release/verify_manifest.py", "scripts/release/write_manifest.py",
        "scripts/release/check_candidate.py", "scripts/release/clean_install.sh", "scripts/release/rollback_rehearsal.sh",
        "scripts/release/compatibility.json",
    ]

    def test_no_banned_words_and_plain_ascii(self):
        for f in self.FILES:
            text = (ROOT / f).read_text()
            self.assertTrue(text.isascii(), f"{f} has a character outside ASCII")
            for w in BANNED:
                self.assertIsNone(re.search(r"\b%s\b" % re.escape(w), text, re.I), f"{f}: {w}")

    def test_scripts_are_executable_where_run_directly(self):
        for f in ("install.sh", "scripts/release/dry_run.sh", "scripts/release/verify_manifest.py",
                  "scripts/release/check_candidate.py", "scripts/release/clean_install.sh", "scripts/release/rollback_rehearsal.sh"):
            self.assertTrue((ROOT / f).stat().st_mode & stat.S_IXUSR, f)


if __name__ == "__main__":
    unittest.main()
