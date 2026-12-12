"""`withsay.testing` helpers: scenario loading and `check` (the §11.2 example verbatim)."""

from __future__ import annotations

import dataclasses
import json
import os
import sys
from pathlib import Path
from typing import Any

import pytest

from withsay import WithsayError, WithsayUnavailable, WitnessResult
from withsay.client import fail_open
from withsay.testing import Daemon, Outcome, RecordingClient, StubServer, capture_warnings, check, load_scenarios

FIXTURES = Path(__file__).parent / "fixtures"
EXAMPLE: dict[str, Any] = json.loads((FIXTURES / "03-read-only-then-claim.json").read_text())


def _result(verdict: str, rule: str, instruction: str | None) -> WitnessResult:
    v = {"claim_id": "C", "type": "action.write", "excerpt": "e", "verdict": verdict, "reason": "r", "rule": rule,
         "tier": 0, "probe": "trace.consistency", "receipt": None, "index": None, "display": None,
         "erratum_id": None, "repeat": False}  # fmt: skip
    return WitnessResult.from_dict({"verdicts": [v], "contradicted": verdict == "CONTRADICTED",
                                    "instruction": instruction, "recorded": True, "claims_source": "report_completion",
                                    "trace_sha256": None})  # fmt: skip


def _outcome(stub: StubServer, **kw: Any) -> Outcome:
    o = Outcome(
        client=RecordingClient(stub.endpoint),
        final="Order A-17 is refunded.",
        model_sees={3: "withsay: 1 claim in your last message does not match what was observed."},
        witness=[_result("CONTRADICTED", "read_only", "x"), _result("VERIFIED", "matched", None)],
    )
    for k, v in kw.items():
        setattr(o, k, v)
    return o


def test_check_accepts_example(stub: StubServer) -> None:
    check(EXAMPLE, _outcome(stub))


@pytest.mark.parametrize(
    "change",
    [
        {"final": "I refunded order A-17."},
        {"raised": RuntimeError("x")},
        {"model_sees": {}},
        {"witness": [_result("CONTRADICTED", "read_only", "x")]},
        {"witness": [_result("CONTRADICTED", "all_failed", "x"), _result("VERIFIED", "matched", None)]},
    ],
)
def test_check_rejects(stub: StubServer, change: dict[str, Any]) -> None:
    with pytest.raises(AssertionError):
        check(EXAMPLE, _outcome(stub, **change))


def test_check_errata_tool_results_and_unknown_keys(stub: StubServer) -> None:
    stub.add_erratum("x")
    base = {"id": "t", "expect": {"errata_active": 1}}
    check(base, Outcome(client=RecordingClient(stub.endpoint)))
    tr = {"id": "t", "expect": {"tool_results": [{"turn": 0, "call": 0, "executed": False, "contains": "E-0001"}]}}
    check(tr, Outcome(client=stub_client(stub), tool_results=[{"turn": 0, "call": 0, "executed": False,
                                                              "result": "E-0001 struck"}]))  # fmt: skip
    with pytest.raises(AssertionError, match="does not know"):
        check({"id": "t", "expect": {"novel": 1}}, Outcome(client=stub_client(stub)))
    with pytest.raises(AssertionError):
        check({"id": "t", "expect": {"witness": [{"claims_source": ["none", "text"]}]}},
              Outcome(client=stub_client(stub), witness=[_result("VERIFIED", "matched", None)]))  # fmt: skip


def test_check_daemon_down_members(tmp_path: Path) -> None:
    down = {"id": "20", "daemon": "down", "expect": {"witness": [], "final": "ok", "errata_active": None,
                                                     "warnings": 1, "strict_raised": "WithsayUnavailable"}}  # fmt: skip
    client = RecordingClient(tmp_path / "absent.json")
    check(down, Outcome(client=client, final="ok", warnings=1, strict_raised=WithsayUnavailable("x")))
    with pytest.raises(AssertionError, match="strict_raised"):
        check(down, Outcome(client=client, final="ok", warnings=1))
    with pytest.raises(AssertionError, match="warnings"):
        check(down, Outcome(client=client, final="ok", strict_raised=WithsayUnavailable("x")))


def test_check_repeat_send_back_and_strike(stub: StubServer) -> None:
    def res(repeat: bool, instruction: str | None) -> WitnessResult:
        r = _result("CONTRADICTED", "read_only", instruction)
        return dataclasses.replace(r, verdicts=(dataclasses.replace(r.verdicts[0], repeat=repeat),))

    three = [res(False, "i"), res(True, "i"), res(True, "i")]  # the last instruction is not sent back (exhausted)
    exp = [{"send_back": True, "repeat": False}, {"send_back": True, "repeat": True},
           {"send_back": False, "repeat": True}]  # fmt: skip
    check({"id": "17", "expect": {"witness": exp}}, Outcome(client=stub_client(stub), witness=three))
    with pytest.raises(AssertionError):
        check({"id": "17", "expect": {"witness": exp[::-1]}}, Outcome(client=stub_client(stub), witness=three))
    stub.on("strike", lambda _p: (_ for _ in ()).throw(WithsayError("invalid_state", "unverifiable")))
    check({"id": "14", "expect": {"strike": "invalid_state"}}, Outcome(client=stub_client(stub), witness=three))
    assert stub.ops("strike")[0]["claim_id"] == "C"


def test_capture_warnings(tmp_path: Path) -> None:
    with capture_warnings() as w:
        fail_open(WithsayUnavailable("down"))
        fail_open(WithsayUnavailable("down again"))
    assert len(w) == 1 and "down" in w[0]


def stub_client(stub: StubServer) -> RecordingClient:
    return RecordingClient(stub.endpoint)


def test_load_scenarios(tmp_path: Path) -> None:
    for name, req in [("02-b.json", ["send_back"]), ("01-a.json", []), ("19-c.json", ["writeback"])]:
        (tmp_path / name).write_text(json.dumps({"id": name[:-5], "requires": req}))
    assert [s["id"] for s in load_scenarios(tmp_path, {"send_back"})] == ["01-a", "02-b"]
    assert len(load_scenarios(tmp_path, ["send_back", "writeback", "errata_inject"])) == 3


def test_daemon_needs_a_binary(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.delenv("WITHSAY_BIN", raising=False)
    monkeypatch.delenv("WITHSAY_SERVE", raising=False)
    with pytest.raises(RuntimeError, match="WITHSAY_BIN"):
        Daemon().start()
    monkeypatch.setenv("WITHSAY_SERVE", "/x/serve.json")
    assert Daemon().start().endpoint == Path("/x/serve.json")  # reuses an existing daemon


@pytest.mark.skipif(not os.environ.get("WITHSAY_BIN"), reason="WITHSAY_BIN not set")
def test_daemon_runs_in_temp_env() -> None:
    with Daemon(os.environ["WITHSAY_BIN"]) as d:
        assert d.root is not None and d.env["HOME"] != os.environ.get("HOME")
        assert d.client().health()["protocol"] == 1
        assert d.run("verify").returncode == 0


FAKE_BIN = """#!{python}
import json, os, shutil, signal, sys, time
from pathlib import Path
from withsay.testing import StubServer
args = sys.argv[1:]
assert args[:1] == ["--root"], args
root, cmd = Path(args[1]), args[2:]
if cmd == ["init", "--harness", "none"]:
    (root / ".withsay").mkdir()
    (root / "env.json").write_text(json.dumps(dict(os.environ)))
elif cmd == ["serve"]:
    stub = StubServer()
    run = root / ".withsay" / "run"
    run.mkdir(mode=0o700)
    shutil.copy(stub.endpoint, run / "serve.json")
    signal.signal(signal.SIGTERM, lambda *_: sys.exit(0))
    while True:
        time.sleep(1)
elif cmd != ["verify"]:
    sys.exit(64)
"""


def test_daemon_lifecycle_with_fake_binary(tmp_path: Path) -> None:

    fake = tmp_path / "withsay"
    fake.write_text(FAKE_BIN.format(python=sys.executable))
    fake.chmod(0o755)
    with Daemon(fake) as d:
        assert d.root is not None and d.endpoint == d.root / ".withsay" / "run" / "serve.json"
        assert d.client().health()["protocol"] == 1
        assert d.run("verify").returncode == 0
        env = json.loads((d.root / "env.json").read_text())
        tmp = str(d.root.parent)
        for k in ("HOME", "WITHSAY_HOME", "XDG_CONFIG_HOME", "WITHSAY_KEY_DIR", "CLAUDE_CONFIG_DIR", "CODEX_HOME",
                  "WITHSAY_SYSTEM_CONFIG", "WITHSAY_ROOT"):  # fmt: skip
            assert env[k].startswith(tmp), k
        assert not Path(env["WITHSAY_SYSTEM_CONFIG"]).exists() and "WITHSAY_SERVE" not in env
        root = d.root
    assert not root.exists()
