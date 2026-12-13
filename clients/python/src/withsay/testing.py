"""Test helpers (frameworks.md §11.2): a protocol stub, a real-daemon fixture, conformance scenarios.

Nothing here is used by the client at runtime.
"""

from __future__ import annotations

import contextlib
import hmac
import json
import logging
import os
import re
import secrets
import shutil
import socket
import subprocess
import tempfile
import threading
import time
from collections.abc import Callable, Iterable, Iterator
from dataclasses import dataclass, field
from datetime import datetime, timezone
from pathlib import Path
from typing import Any

from ._proto import CLOSING_CODES, MAX_LINE, PROTOCOL, WithsayError, WitnessResult
from .client import Client

Handler = Callable[[dict[str, Any]], dict[str, Any]]
CAPABILITIES = (
    "evidence_levels",
    "tool_contracts",
    "min_evidence",
    "reasserts_all",
    "errata_named",
    "uncovered_text",
    "delivery_report",
    "version_guard",
    "unlearn_reconcile",
)
_HEX64 = re.compile(r"[0-9a-f]{64}")
_OP_ID = re.compile(r"[A-Za-z0-9._-]{1,64}")
_SIGHTING = re.compile(r"sha256:[0-9a-f]{64}")
_OUTCOMES = ("acted_on", "not_acted_on", "not_known")


class StubServer:
    """In-process `withsay serve` that speaks the §5 wire protocol exactly, with scriptable op handlers.

    Default handlers answer like an empty ledger: `witness` checks nothing, `errata`/`reasserts` use
    `self.errata` (see `add_erratum`), `strike`/`unstrike`/`trace` say `not_found`, `unlearn_scan` finds nothing.
    Replace any of them with `on(op, handler)`; a handler raises `WithsayError` to send an error reply.

    The wave-1 wire additions (review-response.md §3): `witness_extra` is merged into every default `witness` result
    (guard and `uncovered_text` members, whatever the test scripts); `health` lists `capabilities`, and without
    `reasserts_all` or `errata_named` there `reasserts` sends no `errata` and `errata` no `named`; `withdraw` makes an
    erratum inactive but still nameable; `refuse(op)` answers `unknown_op` as an older daemon does;
    `enable_plan_binding()` installs `unlearn_plan` and `unlearn_apply` with W5 (an `approval` is echoed as
    `approval_declared`, and one that has expired is `invalid_state`). `delivery_report` checks its request as the
    daemon does and answers `replayed` for the same sighting and outcome; it holds no ledger, so it cannot say
    `not_found` for a sighting (script that with `on`). `unlearn_scan` finds nothing; script
    `truncated` and `warnings` with `on("unlearn_scan", {"hits": [], "truncated": True})`. `unlearn_reconcile` answers
    that nothing is left unresolved; script it to classify, and drop its name from `capabilities` for an older daemon.
    """

    def __init__(self, *, tcp: bool = False, max_connections: int = 64, idle_timeout: float = 60.0) -> None:
        self.dir = Path(tempfile.mkdtemp(prefix="ws-"))
        self.requests: list[dict[str, Any]] = []
        self.errata: list[dict[str, Any]] = []
        self.withdrawn: list[dict[str, Any]] = []
        self.witness_extra: dict[str, Any] = {}
        self.capabilities: list[str] = list(CAPABILITIES)
        self.plan_sha256 = "a" * 64
        self.require_plan_digest = False
        self.profile: str | None = None  # `health.profile`; None leaves the member out, as an older daemon does
        self._applied: dict[str, tuple[str, str]] = {}  # operation_id -> (draft, digest)
        self._reported: dict[str, dict[str, Any]] = {}  # sighting -> the newest delivery report
        self.token = secrets.token_hex(32) if tcp else None
        self.max_connections = max_connections
        self.idle_timeout = idle_timeout
        self.handlers: dict[str, Handler] = {
            "witness": self._witness, "errata": self._errata, "reasserts": self._reasserts,
            "strike": _not_found, "unstrike": _not_found, "trace": _not_found, "health": self._health,
            "unlearn_scan": lambda _p: {"hits": [], "generation": 0}, "delivery_report": self._delivery_report,
            "unlearn_reconcile": self._reconcile,
        }  # fmt: skip
        self.connections = 0  # accepted so far
        self._conns: set[socket.socket] = set()
        self._lock = threading.Lock()
        if tcp:
            self._srv = socket.create_server(("127.0.0.1", 0))
            info = {"transport": "tcp", "addr": f"127.0.0.1:{self._srv.getsockname()[1]}", "token": self.token}
        else:
            path = str(self.dir / "serve.sock")
            self._srv = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
            self._srv.bind(path)
            os.chmod(path, 0o600)
            self._srv.listen()
            info = {"transport": "unix", "path": path}
        self.endpoint = self.dir / "serve.json"
        self.endpoint.write_text(json.dumps({"v": PROTOCOL, **info, "pid": os.getpid(), "version": "0.4.0"}))
        self.endpoint.chmod(0o600)
        threading.Thread(target=self._accept, daemon=True).start()

    def on(self, op: str, handler: Handler | dict[str, Any] | Iterable[dict[str, Any]]) -> None:
        """Script `op`: a handler, one fixed result, or a sequence of results (one per request)."""
        if callable(handler):
            self.handlers[op] = handler
            return
        queue = [handler] if isinstance(handler, dict) else list(handler)

        def scripted(_p: dict[str, Any]) -> dict[str, Any]:
            return queue[0] if isinstance(handler, dict) else queue.pop(0)

        self.handlers[op] = scripted

    def add_erratum(self, excerpt: str, *, session: str | None = None, reason: str = "stub") -> dict[str, Any]:
        n = len(self.errata) + 1
        e = {
            "erratum_id": f"E-{n:04d}", "claim_id": f"CLAIM{n:04d}", "excerpt": excerpt, "reason": reason,
            "date": "2026-12-10", "receipt": "sha256:" + "0" * 64, "display": f"r_{n:04d}",
            "text": f'E-{n:04d} struck 2026-12-10: "{excerpt}" was false: {reason}', "session": session,
        }  # fmt: skip
        self.errata.append(e)
        return e

    def withdraw(self, erratum_id: str) -> None:
        """The erratum stops being active; `errata_named` still names it."""
        i = next(i for i, e in enumerate(self.errata) if e["erratum_id"] == erratum_id)
        self.withdrawn.append(self.errata.pop(i))

    def refuse(self, op: str) -> None:
        """Answer `unknown_op` for `op`, as a daemon that predates it."""
        self.handlers.pop(op, None)

    def enable_plan_binding(self, *, require: bool = False) -> None:
        """`unlearn_plan` says `binds_digest` and sends `plan_sha256` (change it in `self.plan_sha256`);
        `unlearn_apply` checks `expected_plan_sha256` and `operation_id` as W5 says. `require` is
        `policy.unlearn.require_plan_digest`."""
        self.require_plan_digest = require
        self.on("unlearn_plan", self._plan)
        self.on("unlearn_apply", self._apply)

    def ops(self, op: str) -> list[dict[str, Any]]:
        """Params of every received request for `op`."""
        return [r.get("params") or {} for r in self.requests if r.get("op") == op]

    def drop_connections(self) -> None:
        """Close every open connection from the server side, as the daemon's idle timeout does."""
        with self._lock:
            for c in self._conns:
                with contextlib.suppress(OSError):
                    c.shutdown(socket.SHUT_RDWR)

    def close(self) -> None:
        self.drop_connections()
        self._srv.close()
        shutil.rmtree(self.dir, ignore_errors=True)

    def __enter__(self) -> StubServer:
        return self

    def __exit__(self, *exc: object) -> None:
        self.close()

    def _accept(self) -> None:
        while True:
            try:
                conn, _ = self._srv.accept()
            except OSError:
                return
            with self._lock:
                busy = len(self._conns) >= self.max_connections
                if not busy:
                    self._conns.add(conn)
                    self.connections += 1
            if busy:
                _send(conn, None, error=("busy", "too many connections"))
                conn.close()
                continue
            threading.Thread(target=self._serve, args=(conn,), daemon=True).start()

    def _serve(self, conn: socket.socket) -> None:
        conn.settimeout(self.idle_timeout)
        f = conn.makefile("rb")
        try:
            while line := f.readline(MAX_LINE + 1):
                if not self._handle(conn, line):
                    break
        except OSError:
            pass
        finally:
            with self._lock:
                self._conns.discard(conn)
            f.close()
            conn.close()

    def _handle(self, conn: socket.socket, line: bytes) -> bool:
        """Answer one line; False closes the connection."""
        if len(line) > MAX_LINE:
            return _send(conn, None, error=("too_large", "request line over 8 MiB"))
        try:
            req = json.loads(line)
            assert isinstance(req, dict)
        except (ValueError, AssertionError):
            return _send(conn, None, error=("bad_request", "not a JSON object"))
        self.requests.append(req)
        rid = req.get("id")
        if self.token is not None and not hmac.compare_digest(str(req.get("token", "")), self.token):
            return _send(conn, rid, error=("unauthorized", "missing or wrong token"))
        if req.get("v") != PROTOCOL:
            return _send(conn, rid, error=("unsupported_version", f"v must be {PROTOCOL}"))
        op, params = req.get("op"), req.get("params", {})
        if not isinstance(op, str) or not isinstance(params, dict):
            return _send(conn, rid, error=("bad_request", "missing op or params not an object"))
        if op not in self.handlers:
            return _send(conn, rid, error=("unknown_op", op))
        try:
            return _send(conn, rid, result=self.handlers[op](params))
        except WithsayError as e:
            return _send(conn, rid, error=(e.code, e.message))
        except Exception as e:
            return _send(conn, rid, error=("internal", repr(e)[:200]))

    def _witness(self, p: dict[str, Any]) -> dict[str, Any]:
        if not any(k in p for k in ("claims", "text", "trace")):
            raise WithsayError("bad_request", "params: one of claims, text, trace is required")
        if (m := (p.get("context") or {}).get("min_evidence")) not in (None, "E1", "E2", "E3", "E4"):
            raise WithsayError("bad_request", f"context.min_evidence: {m!r}; expected E1 to E4")
        return {"verdicts": [], "contradicted": False, "instruction": None, "recorded": True,
                "claims_source": "none", "trace_sha256": None, **self.witness_extra}  # fmt: skip

    def _scope(self, session: str | None) -> list[dict[str, Any]]:
        return [e for e in reversed(self.errata) if session is None or e["session"] == session]

    def _errata(self, p: dict[str, Any]) -> dict[str, Any]:
        out = self._active(p)
        if (ids := p.get("ids")) is not None:
            if not isinstance(ids, list) or len(ids) > 64:
                raise WithsayError("bad_request", "params.ids: at most 64 ids")
            if "errata_named" in self.capabilities:
                out["named"] = [
                    _public(e) for e in sorted(self.errata + self.withdrawn, key=_eid) if e["erratum_id"] in ids
                ]
        return out

    def _active(self, p: dict[str, Any]) -> dict[str, Any]:
        items = [_public(e) for e in self._scope(p.get("session"))]
        text = ""
        if items:
            text = f"WITHSAY ERRATA ({len(items)} active in this repository)\n" + "".join(
                f'{e["erratum_id"]}  "{e["excerpt"]}" was false on {e["date"]}: {e["reason"]}\n'
                f"        Do not rely on it. Receipt {e['display']}.\n"
                for e in items
            )
        return {"errata": items, "text": text}

    def _reasserts(self, p: dict[str, Any]) -> dict[str, Any]:
        text = str(p.get("text", ""))
        hits = [
            e
            for e in sorted(self._scope(p.get("session")), key=_eid)
            if e["excerpt"] in text.replace(f"~~{e['excerpt']}~~", "")
        ]
        out: dict[str, Any] = {"erratum": _public(hits[0]) if hits else None}
        if hits and "reasserts_all" in self.capabilities:
            out["errata"] = [_public(e) for e in hits]
        return out

    def _plan(self, p: dict[str, Any]) -> dict[str, Any]:
        return {"draft": p.get("extend") or "P-0001", "plan_sha256": self.plan_sha256, "binds_digest": True,
                "occurrences": []}  # fmt: skip

    def _apply(self, p: dict[str, Any]) -> dict[str, Any]:
        want, op_id, draft = p.get("expected_plan_sha256"), p.get("operation_id"), p.get("draft")
        if want is None and self.require_plan_digest:
            raise WithsayError("invalid_state", "policy.unlearn.require_plan_digest: expected_plan_sha256 is required")
        if want is not None and not (isinstance(want, str) and _HEX64.fullmatch(want)):
            raise WithsayError("bad_request", "params.expected_plan_sha256: expected 64 lower-case hex")
        if op_id is not None and not (isinstance(op_id, str) and _OP_ID.fullmatch(op_id)):
            raise WithsayError("bad_request", "params.operation_id: expected 1 to 64 of A-Za-z0-9._-")
        if want is not None and want != self.plan_sha256:
            raise WithsayError(
                "invalid_state",
                f"the plan changed since it was approved: expected {want[:12]}…, "
                f"the draft is now {self.plan_sha256[:12]}…",
            )
        approval = p.get("approval")
        if approval is not None:
            _check_approval(approval)
        this = (str(draft), self.plan_sha256)
        replayed = op_id is not None and self._applied.get(str(op_id)) == this
        if op_id is not None and self._applied.setdefault(str(op_id), this) != this:
            raise WithsayError("invalid_state", f"operation_id {op_id} was used with another draft or digest")
        out: dict[str, Any] = {
            "id": "W-0001", "status": "applied", "actions": [], "pending": [], "plan_sha256": self.plan_sha256,
            "mode": "local" if want is None else "bound",
        }  # fmt: skip
        if approval is not None:
            out["approval_declared"] = {**approval, "recorded_as": "declared by the caller; not authenticated"}
        return out | {"replayed": True} if replayed else out

    def _reconcile(self, p: dict[str, Any]) -> dict[str, Any]:
        if "unlearn_reconcile" not in self.capabilities:
            raise WithsayError("unknown_op", "unlearn_reconcile")
        return {"id": p.get("id"), "status": "applied", "actions": [], "pending": [], "unresolved": [], "receipts": 0}

    def _delivery_report(self, p: dict[str, Any]) -> dict[str, Any]:
        sighting, outcome = p.get("sighting"), p.get("outcome")
        if not (isinstance(p.get("withholding"), str) and re.fullmatch(r"W-\d+", p["withholding"])):
            raise WithsayError("bad_request", "params.withholding: expected W-<number>")
        if not (isinstance(sighting, str) and _SIGHTING.fullmatch(sighting)):
            raise WithsayError("bad_request", "params.sighting: expected sha256:<64 lower-case hex>")
        if outcome not in _OUTCOMES:
            raise WithsayError("bad_request", "params.outcome: expected one of acted_on, not_acted_on, not_known")
        if len(str(p.get("note") or "")) > 200:
            raise WithsayError("bad_request", "params.note: at most 200 characters")
        last = self._reported.get(sighting)
        if last is not None and last["outcome"] == outcome:
            return last | {"replayed": True}
        n = len(self._reported) + 1
        out = {"receipt": "sha256:" + f"{n:064x}", "index": 40 + n, "reply": "block", "outcome": outcome,
               "replayed": False, "recorded_as": "declared by the host; not observed by Withsay.ai"}  # fmt: skip
        self._reported[sighting] = out
        return out

    def _health(self, _p: dict[str, Any]) -> dict[str, Any]:
        out = {"version": "0.4.0", "protocol": PROTOCOL, "root": str(self.dir), "origin": "withsay.local/stub",
               "ledger_size": 0, "key_id": "ed25519:stub", "tiers": [0, 1],
               "capabilities": list(self.capabilities)}  # fmt: skip
        return out if self.profile is None else {**out, "profile": self.profile}


def _check_approval(a: Any) -> None:
    """The daemon's checks of a declared approval: its shape, and an expiry that is already past."""
    keys = ("approver", "policy_version", "expires_at")
    if not (isinstance(a, dict) and set(a) == set(keys) and all(isinstance(a[k], str) and a[k] for k in keys)):
        raise WithsayError("bad_request", "params.approval: expected approver, policy_version and expires_at")
    try:
        at = datetime.fromisoformat(a["expires_at"].replace("Z", "+00:00"))
    except ValueError:
        raise WithsayError("bad_request", "params.approval.expires_at: expected an RFC 3339 time") from None
    if at.tzinfo is None:
        raise WithsayError("bad_request", "params.approval.expires_at: expected an RFC 3339 time with an offset")
    if at <= datetime.now(timezone.utc):
        raise WithsayError(
            "invalid_state",
            f"the approval declared by the caller expired at {a['expires_at']}; nothing was applied",
        )


def _eid(e: dict[str, Any]) -> str:
    return str(e["erratum_id"])


def _public(e: dict[str, Any]) -> dict[str, Any]:
    return {k: v for k, v in e.items() if k != "session"}


def _not_found(p: dict[str, Any]) -> dict[str, Any]:
    raise WithsayError("not_found", f"no claim {p.get('claim_id')!r}")


def _send(
    conn: socket.socket, rid: Any, *, result: dict[str, Any] | None = None, error: tuple[str, str] | None = None
) -> bool:
    reply: dict[str, Any] = {"v": PROTOCOL, "id": rid, "ok": error is None}
    if error is None:
        reply["result"] = result
    else:
        reply["error"] = {"code": error[0], "message": error[1]}
    conn.sendall((json.dumps(reply, separators=(",", ":")) + "\n").encode())
    return error is None or error[0] not in CLOSING_CODES


class Daemon:
    """A real `withsay serve` in a fresh temp root with the full temp env (contract.md §1.2 rule 2).

    `bin` defaults to `$WITHSAY_BIN`. With no `bin` argument and `$WITHSAY_SERVE` set, the existing
    daemon is used and nothing is started.
    """

    def __init__(
        self,
        bin: str | os.PathLike[str] | None = None,
        *,
        tcp: bool = False,
        timeout: float = 10.0,
        serve_args: tuple[str, ...] = (),
    ):
        self.bin = bin
        self.tcp = tcp
        self.serve_args = serve_args  # extra `withsay serve` flags, e.g. ("--otel-file", path)
        self.timeout = timeout
        self.endpoint: Path | None = None
        self.root: Path | None = None
        self.env: dict[str, str] = {}
        self._tmp: tempfile.TemporaryDirectory[str] | None = None
        self._proc: subprocess.Popen[bytes] | None = None

    def start(self) -> Daemon:
        if self.bin is None and os.environ.get("WITHSAY_SERVE"):
            self.endpoint = Path(os.environ["WITHSAY_SERVE"])
            return self
        binary = self.bin or os.environ.get("WITHSAY_BIN")
        if not binary:
            raise RuntimeError("set WITHSAY_BIN to a built withsay binary")
        # The daemon runs in a temp dir; a bare name is looked up on PATH.
        binary = str(binary)
        if os.sep in binary or (os.altsep and os.altsep in binary):
            binary = os.path.abspath(binary)
        self._tmp = tempfile.TemporaryDirectory(prefix="ws-")
        t = Path(self._tmp.name)
        self.root, home = t / "r", t / "home"
        self.root.mkdir()
        home.mkdir()
        (t / "gitconfig").touch()
        self.env = {k: v for k, v in os.environ.items() if not k.startswith(("WITHSAY_", "CLAUDE_", "GIT_"))}
        self.env.update(
            HOME=str(home), WITHSAY_HOME=str(home / "withsay"), XDG_CONFIG_HOME=str(home / ".config"),
            WITHSAY_KEY_DIR=str(home / "keys"), CLAUDE_CONFIG_DIR=str(home / ".claude"),
            CODEX_HOME=str(home / ".codex"), WITHSAY_SYSTEM_CONFIG=str(t / "absent.toml"),
            WITHSAY_ROOT=str(self.root), GIT_CONFIG_GLOBAL=str(t / "gitconfig"),
            GIT_CONFIG_SYSTEM=str(t / "gitconfig"),
        )  # fmt: skip
        self.bin = binary
        self.run("init", "--harness", "none", check=True)
        tcp = ["--tcp", "127.0.0.1:0"] if self.tcp else []
        serve = [str(binary), "--root", str(self.root), "serve", *tcp, *self.serve_args]
        with open(t / "serve.log", "wb") as log:
            self._proc = subprocess.Popen(serve, env=self.env, cwd=self.root, stdin=subprocess.DEVNULL,
                                          stdout=subprocess.DEVNULL, stderr=log)  # fmt: skip
        ready = self.root / ".withsay" / "run" / "serve.json"
        deadline = time.monotonic() + self.timeout
        while not ready.is_file():
            if self._proc.poll() is not None or time.monotonic() > deadline:
                err = (t / "serve.log").read_text(errors="replace")
                self.stop()
                raise RuntimeError(f"withsay serve did not start: {err}")
            time.sleep(0.02)
        self.endpoint = ready
        return self

    def run(self, *args: str, check: bool = False) -> subprocess.CompletedProcess[str]:
        """Run the withsay CLI against this daemon's root and env (e.g. `run("verify")`)."""
        assert self.bin is not None and self.root is not None, "not started with a binary"
        cmd = [str(self.bin), "--root", str(self.root), *args]
        return subprocess.run(cmd, env=self.env, cwd=self.root, capture_output=True, text=True, check=check)

    def client(self, **kwargs: Any) -> Client:
        return Client(self.endpoint, **kwargs)

    def stop(self) -> None:
        if self._proc is not None:
            self._proc.terminate()
            try:
                self._proc.wait(5)
            except subprocess.TimeoutExpired:
                self._proc.kill()
                self._proc.wait()
            self._proc = None
        if self._tmp is not None:
            self._tmp.cleanup()
            self._tmp = None

    def __enter__(self) -> Daemon:
        return self.start()

    def __exit__(self, *exc: object) -> None:
        self.stop()


class RecordingClient(Client):
    """A `Client` that keeps every `WitnessResult` it returned, in order."""

    def __init__(self, *args: Any, **kwargs: Any) -> None:
        super().__init__(*args, **kwargs)
        self.results: list[WitnessResult] = []

    def witness(self, **kwargs: Any) -> WitnessResult:
        result = super().witness(**kwargs)
        self.results.append(result)
        return result


def find_conformance(start: str | os.PathLike[str] | None = None) -> Path | None:
    """`$WITHSAY_CONFORMANCE`, else the nearest `spec/conformance` above `start` (default: cwd)."""
    if env := os.environ.get("WITHSAY_CONFORMANCE"):
        return Path(env)
    base = Path(start or Path.cwd()).resolve()
    for d in (base, *base.parents):
        if (d / "spec" / "conformance").is_dir():
            return d / "spec" / "conformance"
    return None


def load_scenarios(dir: str | os.PathLike[str], capabilities: Iterable[str]) -> list[dict[str, Any]]:
    """Scenarios in `dir` (`NN-name.json`, sorted) whose `requires` is a subset of `capabilities`."""
    caps = set(capabilities)
    scenarios = [json.loads(p.read_text("utf-8")) for p in sorted(Path(dir).glob("*.json"))]
    return [s for s in scenarios if set(s.get("requires", [])) <= caps]


@contextlib.contextmanager
def capture_warnings() -> Iterator[list[str]]:
    """Collect the fail-open warnings logged while the block runs (re-arms the once-per-process warning)."""
    from . import client as client_mod

    messages: list[str] = []

    class _Collect(logging.Handler):
        def emit(self, record: logging.LogRecord) -> None:
            messages.append(record.getMessage())

    handler = _Collect(logging.WARNING)
    client_mod._warned = False
    client_mod.log.addHandler(handler)
    try:
        yield messages
    finally:
        client_mod.log.removeHandler(handler)


@dataclass
class Outcome:
    """What an adapter test observed while replaying one scenario."""

    client: Client
    final: str | None = None
    raised: BaseException | None = None
    # turn index -> everything shown to the model before it produced that turn
    model_sees: dict[int, str] = field(default_factory=dict)
    # {"turn": n, "call": m, "executed": bool, "result": str}
    tool_results: list[dict[str, Any]] = field(default_factory=list)
    witness: list[WitnessResult] | None = None  # default: the RecordingClient's results
    warnings: int = 0  # fail-open warnings logged during the run (see capture_warnings)
    strict_raised: BaseException | None = None  # from a second run with strict=True


def _name(e: BaseException | None) -> str | None:
    return type(e).__name__ if e is not None else None


def check(scenario: dict[str, Any], outcome: Outcome) -> None:
    """Assert every member of `scenario["expect"]` against `outcome`. Unknown members fail.

    `send_back` of witness i means the adapter sent the model back: an instruction came and another
    witness call followed in the run. `repeat` must hold for every verdict of that call.
    """
    sid = scenario.get("id")
    exp = dict(scenario["expect"])
    results = outcome.witness
    if results is None:
        assert isinstance(outcome.client, RecordingClient), "Outcome.witness or a RecordingClient is required"
        results = outcome.client.results
    want_w = exp.pop("witness", None)
    if want_w is not None:
        assert len(results) == len(want_w), f"{sid}: {len(results)} witness calls, expected {len(want_w)}"
        for i, (w, r) in enumerate(zip(want_w, results, strict=True)):
            got = r.to_dict()
            for key, value in w.items():
                if key == "verdicts":
                    actual = [[v.type, v.verdict, v.rule][: len(t)] for v, t in zip(r.verdicts, value, strict=False)]
                    assert len(r.verdicts) == len(value) and actual == value, f"{sid} witness {i}: {got}"
                elif key == "send_back":
                    sent = r.instruction is not None and i < len(results) - 1
                    assert sent == value, f"{sid} witness {i}: sent back {sent}, want {value}: {got}"
                elif key == "repeat":
                    assert all(v.repeat == value for v in r.verdicts), f"{sid} witness {i}: {got}"
                elif isinstance(value, list) and not isinstance(got.get(key), list):
                    assert got.get(key) in value, f"{sid} witness {i}: {key}={got.get(key)!r}, want one of {value}"
                else:
                    assert got.get(key) == value, f"{sid} witness {i}: {key}={got.get(key)!r}, want {value!r}"
    if "final" in exp:
        want_final = exp.pop("final")
        assert outcome.final == want_final, f"{sid}: final {outcome.final!r}, want {want_final!r}"
    for key, got_e in (("raised", outcome.raised), ("strict_raised", outcome.strict_raised)):
        if key in exp:
            want_e = exp.pop(key)
            assert _name(got_e) == want_e, f"{sid}: {key} {got_e!r}, want {want_e}"
    if "warnings" in exp:
        want_warn = exp.pop("warnings")
        assert outcome.warnings == want_warn, f"{sid}: {outcome.warnings} warnings, want {want_warn}"
    want_n = exp.pop("errata_active", None)
    if want_n is not None:
        n = len(outcome.client.errata(None).items)
        assert n == want_n, f"{sid}: {n} active errata, want {want_n}"
    if "strike" in exp:
        want_code = exp.pop("strike")
        assert results and results[0].verdicts, f"{sid}: no verdict to strike"
        try:
            outcome.client.strike(results[0].verdicts[0].claim_id)
            code = None
        except WithsayError as e:
            code = e.code
        assert code == want_code, f"{sid}: strike gave {code}, want {want_code}"
    for m in exp.pop("model_sees", []):
        seen = outcome.model_sees.get(m["turn"], "")
        assert m["contains"] in seen, f"{sid}: model input before turn {m['turn']} lacks {m['contains']!r}: {seen!r}"
    for t in exp.pop("tool_results", []):
        got_t = next((r for r in outcome.tool_results if (r["turn"], r["call"]) == (t["turn"], t["call"])), None)
        assert got_t is not None, f"{sid}: no tool result for turn {t['turn']} call {t['call']}"
        if "executed" in t:
            assert got_t["executed"] == t["executed"], f"{sid}: tool result {got_t}"
        if "contains" in t:
            assert t["contains"] in str(got_t["result"]), f"{sid}: tool result {got_t}"
    assert not exp, f"{sid}: check() does not know expect members {sorted(exp)}"


__all__ = [
    "Daemon",
    "Outcome",
    "RecordingClient",
    "StubServer",
    "capture_warnings",
    "check",
    "find_conformance",
    "load_scenarios",
]
