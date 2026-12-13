"""Wire protocol v1 of `withsay serve`: discovery, framing, result types, errors (frameworks.md §5, §7.2)."""

from __future__ import annotations

import ipaddress
import json
import os
from collections.abc import Callable
from dataclasses import asdict, dataclass
from pathlib import Path
from typing import Any, TypeVar

T = TypeVar("T")

PROTOCOL = 1
MAX_LINE = 8 * 1024 * 1024
CONNECT_TIMEOUT = 0.2
# Error codes after which the daemon closes the connection (§5.3).
CLOSING_CODES = frozenset({"unauthorized", "too_large", "busy"})


class WithsayError(Exception):
    """Any `{"ok": false}` reply from the daemon."""

    retry_after_ms: int | None = None  # the reply's `data.retry_after_ms` (`busy`, `timeout`)

    def __init__(self, code: str, message: str) -> None:
        super().__init__(f"{code}: {message}")
        self.code = code
        self.message = message


class WithsayUnavailable(WithsayError):
    """No endpoint found, connect/read failure, or timeout."""

    def __init__(self, message: str) -> None:
        super().__init__("unavailable", message)


class WithsayContradicted(WithsayError):
    """Raised by adapters with `on_exhausted="raise"` when retries are exhausted."""

    def __init__(self, result: WitnessResult) -> None:
        super().__init__("contradicted", result.instruction or "claims contradicted")
        self.result = result


class WithsayIncomplete(WithsayError):
    """A guarded write or an answer held because the check of it was cut or did not run in full
    (`on_incomplete="stop"`). `why` says how."""

    def __init__(self, why: str) -> None:
        super().__init__("incomplete_check", why)
        self.why = why


@dataclass(frozen=True)
class Verdict:
    claim_id: str
    type: str
    excerpt: str
    verdict: str
    reason: str
    rule: str | None
    tier: int
    probe: str | None
    receipt: str | None
    index: int | None
    display: str | None
    erratum_id: str | None
    repeat: bool
    evidence: str | None = None  # "E0" to "E4"; None from a daemon that does not state it
    identity: str | None = None  # "exact" | "bounded", on a match only
    reason_code: str | None = None
    replayed: bool = False  # the receipt was recorded by an earlier, identical request (§21.2)


_OPTIONAL_VERDICT = ("evidence", "identity", "reason_code", "replayed")


@dataclass(frozen=True)
class Hit:
    """One place a withheld marker was found in a text. `range` is in bytes of the text as sent and is absent from a
    `witness` result's `withheld` list."""

    text: int
    id: str
    marker: int
    range: tuple[int, int] | None = None

    @classmethod
    def from_dict(cls, d: dict[str, Any]) -> Hit:
        r = d.get("range")
        return cls(int(d["text"]), str(d["id"]), int(d["marker"]), (int(r[0]), int(r[1])) if r else None)


@dataclass(frozen=True)
class VersionHit:
    """One (source version, active withholding) match of a scan (frameworks.md §20.1)."""

    version: int  # index into the versions sent
    id: str  # withholding id


@dataclass(frozen=True)
class ScanResult:
    """`Client.scan_detailed`: the hits and whether the scan saw everything. `reply` is the result as received."""

    hits: tuple[Hit, ...]
    complete: bool  # `not truncated and not warnings`
    truncated: bool
    warnings: tuple[str, ...]
    reply: dict[str, Any]
    version_hits: tuple[VersionHit, ...] = ()
    generation: int | None = None  # of the active set; None from a daemon without `version_guard`

    @classmethod
    def from_dict(cls, d: dict[str, Any]) -> ScanResult:
        truncated, warnings = d.get("truncated") is True, tuple(str(w) for w in d.get("warnings") or ())
        hits = tuple(Hit.from_dict(h) for h in d["hits"])
        versions = tuple(VersionHit(int(h["version"]), str(h["id"])) for h in d.get("version_hits") or ())
        generation = None if d.get("generation") is None else int(d["generation"])
        return cls(hits, not truncated and not warnings, truncated, warnings, d, versions, generation)


@dataclass(frozen=True)
class Notice:
    """The fixed sentence an adapter injects where it injects errata, for one withholding."""

    id: str
    text: str

    @classmethod
    def from_dict(cls, d: dict[str, Any]) -> Notice:
        return cls(str(d["id"]), str(d["text"]))


@dataclass(frozen=True)
class WitnessResult:
    verdicts: tuple[Verdict, ...]
    contradicted: bool
    instruction: str | None
    recorded: bool
    claims_source: str
    trace_sha256: str | None
    otel: dict[str, Any] | None = None  # set only when the trace was an OTLP document (frameworks.md §14.2)
    withheld: tuple[Hit, ...] = ()  # withheld content the answer repeats; empty when none
    policy: str | None = None  # the daemon's guard policy ("block", "report", "off"), sent with `withheld`
    guard_error: str | None = None  # the guard could not run
    guard_truncated: bool = False  # the guard scan stopped at a bound (sent only as true)
    guard_warnings: tuple[str, ...] = ()  # lines: the guard cannot match something
    uncovered_text: tuple[dict[str, str], ...] = ()  # advisory, unsigned: `{type, excerpt, why}`
    record_error: str | None = None  # why `recorded` is false, under `receipt_required` (§21.2)
    timing: dict[str, Any] | None = None  # `{queue_ms, check_ms, record_ms, encode_ms}`, when asked for

    @property
    def unresolved(self) -> tuple[str, ...]:
        """Short reasons the guard did not run in full; empty when it did. `uncovered_text` adds none."""
        why = [f"guard error: {self.guard_error}"] if self.guard_error is not None else []
        if self.guard_truncated:
            why.append("guard scan was cut")
        return (*why, *(f"guard warning: {w}" for w in self.guard_warnings))

    def to_dict(self) -> dict[str, Any]:
        """The wire `result` object."""
        d = asdict(self)
        d["verdicts"] = [{k: v for k, v in asdict(x).items() if k not in _OPTIONAL_VERDICT or v not in (None, False)}
                         for x in self.verdicts]  # fmt: skip
        for k in ("otel", "guard_error", "record_error", "timing"):
            if d[k] is None:
                del d[k]
        for k in ("guard_warnings", "uncovered_text"):
            d[k] = list(d[k])
        for k in ("guard_truncated", "guard_warnings", "uncovered_text"):
            if not d[k]:
                del d[k]
        d["withheld"] = [{k: v for k, v in h.items() if k != "range" or v is not None} for h in d["withheld"]]
        if not d["withheld"]:
            del d["withheld"]
        if d["policy"] is None:
            del d["policy"]
        return d

    @classmethod
    def from_dict(cls, d: dict[str, Any]) -> WitnessResult:
        return cls(
            verdicts=tuple(_verdict(v) for v in d["verdicts"]),
            contradicted=bool(d["contradicted"]),
            instruction=d.get("instruction"),
            recorded=bool(d.get("recorded")),
            claims_source=str(d.get("claims_source") or "none"),
            trace_sha256=d.get("trace_sha256"),
            otel=d.get("otel"),
            withheld=tuple(Hit.from_dict(h) for h in d.get("withheld") or ()),
            policy=d.get("policy"),
            guard_error=d.get("guard_error"),
            guard_truncated=d.get("guard_truncated") is True,
            guard_warnings=tuple(d.get("guard_warnings") or ()),
            uncovered_text=tuple(dict(u) for u in d.get("uncovered_text") or ()),
            record_error=d.get("record_error"),
            timing=d.get("timing"),
        )


def _verdict(v: dict[str, Any]) -> Verdict:
    d: dict[str, Any] = {f: v.get(f) for f in Verdict.__dataclass_fields__}
    d["repeat"], d["tier"] = bool(d["repeat"]), int(d["tier"] or 0)
    d["replayed"] = d["replayed"] is True
    return Verdict(**d)


@dataclass(frozen=True)
class Erratum:
    erratum_id: str
    claim_id: str
    excerpt: str
    reason: str
    date: str
    receipt: str
    display: str
    text: str

    @classmethod
    def from_dict(cls, d: dict[str, Any]) -> Erratum:
        return cls(**{f: d[f] for f in cls.__dataclass_fields__})


@dataclass(frozen=True)
class Errata:
    items: tuple[Erratum, ...]
    text: str
    notices: tuple[Notice, ...] = ()  # one fixed notice per active withholding (withholding design U15)

    def render(self) -> str:
        return self.text

    def __bool__(self) -> bool:
        return bool(self.items)

    @classmethod
    def from_dict(cls, d: dict[str, Any]) -> Errata:
        return cls(
            tuple(Erratum.from_dict(e) for e in d["errata"]),
            str(d.get("text") or ""),
            tuple(Notice.from_dict(n) for n in d.get("notices") or ()),
        )


@dataclass(frozen=True)
class Endpoint:
    transport: str  # "unix" | "tcp"
    address: str  # socket path, or "host:port"
    token: str | None

    def host_port(self) -> tuple[str, int]:
        host, _, port = self.address.rpartition(":")
        return host.strip("[]"), int(port)


def find_serve_json(endpoint: str | os.PathLike[str] | None = None) -> Path | None:
    """Explicit path, then `$WITHSAY_SERVE`, then `.withsay/run/serve.json` walking up from the cwd."""
    if endpoint is not None:
        return Path(endpoint)
    if env := os.environ.get("WITHSAY_SERVE"):
        return Path(env)
    for d in (Path.cwd(), *Path.cwd().parents):
        if (p := d / ".withsay" / "run" / "serve.json").is_file():
            return p
    return None


def discover(endpoint: str | os.PathLike[str] | None = None) -> Endpoint:
    path = find_serve_json(endpoint)
    if path is None:
        raise WithsayUnavailable("no withsay serve endpoint found (run `withsay serve`)")
    try:
        d = json.loads(path.read_text("utf-8"))
        if d.get("v") != PROTOCOL:
            raise WithsayUnavailable(f"{path}: unsupported serve.json version {d.get('v')!r}")
        if d["transport"] == "unix":
            ep = Endpoint("unix", str(d["path"]), None)
        elif d["transport"] == "tcp":
            ep = Endpoint("tcp", str(d["addr"]), str(d["token"]))
        else:
            raise WithsayUnavailable(f"{path}: unknown transport {d['transport']!r}")
        if endpoint is None and not os.environ.get("WITHSAY_SERVE") and not _trusted(path, ep):
            raise WithsayUnavailable(f"ignoring {path}: not a local endpoint in a file only this user can write")
        return ep
    except (OSError, ValueError, KeyError, TypeError, AttributeError) as e:
        raise WithsayUnavailable(f"cannot read {path}: {e}") from e


def _trusted(path: Path, ep: Endpoint) -> bool:
    """A serve.json found by walking up may be planted in an untrusted checkout: use it only for a unix socket or
    loopback TCP, and on POSIX only when the file is ours and not group/world-writable."""
    if ep.transport == "tcp" and not ipaddress.ip_address(ep.host_port()[0]).is_loopback:
        return False
    if not hasattr(os, "getuid"):
        return True
    st = path.stat()
    return st.st_uid == os.getuid() and not st.st_mode & 0o022


def encode(rid: str, op: str, params: dict[str, Any], token: str | None) -> bytes:
    req: dict[str, Any] = {"v": PROTOCOL, "id": rid, "op": op}
    if token is not None:
        req["token"] = token
    req["params"] = params
    # json.dumps escapes control characters, so the line never contains a raw newline. A lone surrogate becomes "?".
    try:
        line = (json.dumps(req, ensure_ascii=False, separators=(",", ":")) + "\n").encode("utf-8", "replace")
    except (TypeError, ValueError) as e:  # fail open in adapters, like any other WithsayError
        raise WithsayError("bad_request", f"cannot encode the request: {e}") from e
    if len(line) > MAX_LINE:
        raise WithsayError("too_large", f"request is {len(line)} bytes; the limit is {MAX_LINE}")
    return line


def decode(line: bytes, rid: str) -> dict[str, Any]:
    """The `result` of a reply line, or the reply's error raised as `WithsayError`."""
    try:
        reply = json.loads(line)
        if reply.get("id") not in (rid, None):
            raise WithsayError("internal", f"reply id {reply.get('id')!r} does not match request {rid!r}")
        if reply.get("ok") is True:
            result = reply.get("result")
            return result if isinstance(result, dict) else {}
        err = reply["error"]
        error = WithsayError(str(err.get("code") or "internal"), str(err.get("message") or ""))
        data = err.get("data")
        if isinstance(data, dict) and type(data.get("retry_after_ms")) is int:
            error.retry_after_ms = data["retry_after_ms"]
        raise error
    except (ValueError, KeyError, TypeError, AttributeError) as e:
        raise WithsayError("internal", f"malformed reply from withsay serve: {e}") from e


def parse(convert: Callable[[dict[str, Any]], T], result: dict[str, Any]) -> T:
    """Apply a result converter; a reply missing expected members is a `WithsayError`, not a `KeyError`."""
    try:
        return convert(result)
    except (KeyError, TypeError, ValueError, AttributeError) as e:
        raise WithsayError("internal", f"malformed result from withsay serve: {e!r}") from e
