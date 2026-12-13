"""Blocking and asyncio clients for `withsay serve` (frameworks.md §7.2)."""

from __future__ import annotations

import asyncio
import contextlib
import logging
import os
import socket
import threading
from collections.abc import Callable, Sequence
from dataclasses import dataclass
from typing import Any, BinaryIO, Generic, TypeVar

from ._proto import (
    CLOSING_CODES,
    CONNECT_TIMEOUT,
    MAX_LINE,
    Endpoint,
    Errata,
    Erratum,
    Hit,
    ScanResult,
    WithsayError,
    WithsayUnavailable,
    WitnessResult,
    decode,
    discover,
    encode,
    parse,
)

T = TypeVar("T")
MAX_NAMED_IDS = 64


@dataclass(frozen=True)
class _Req(Generic[T]):
    op: str
    params: dict[str, Any]
    convert: Callable[[dict[str, Any]], T]


log = logging.getLogger("withsay")
_warned = False


def _profile_of(health: dict[str, Any]) -> str:
    """Only the exact value `strict` is strict; anything else, or no field, is `standard`."""
    return "strict" if health.get("profile") == "strict" else "standard"


def _capabilities_of(health: dict[str, Any]) -> frozenset[str]:
    return frozenset(str(c) for c in health.get("capabilities") or ())


def fail_open(err: WithsayError, *, strict: bool = False) -> None:
    """§7.3.6 for adapters: re-raise under `strict`, else log one warning per process and carry on."""
    global _warned
    if strict:
        raise err
    if not _warned:
        _warned = True
        log.warning("withsay: %s; answers are not being checked", err)


# Request builders shared by Client and AsyncClient: (op, params, result converter).
def _witness(
    claims: list[dict[str, Any]] | None,
    text: str | None,
    trace: dict[str, Any] | None,
    tools: dict[str, str | dict[str, Any]] | None,
    harness: str,
    session: str | None,
    turn: str | None,
    agent_id: str | None,
    tiers: tuple[int, ...],
    sources: list[dict[str, str]] | None = None,
    trace_sources: bool = False,
    min_evidence: str | None = None,
    evidence: str | None = None,
    operation: str | None = None,
    scope: str | None = None,
    timing: bool = False,
) -> _Req[WitnessResult]:
    pairs = (("claims", claims), ("text", text), ("trace", trace), ("tools", tools), ("sources", sources))
    params: dict[str, Any] = {k: v for k, v in pairs if v is not None}
    if trace_sources:
        params["trace_sources"] = True
    ctx = {"harness": harness, "session": session, "turn": turn, "agent_id": agent_id,
           "evidence": evidence, "operation": operation, "scope": scope, "timing": timing or None}  # fmt: skip
    params["context"] = {k: v for k, v in ctx.items() if v is not None} | {"tiers": list(tiers)}
    if min_evidence is not None:
        params["context"]["min_evidence"] = min_evidence
    return _Req("witness", params, WitnessResult.from_dict)


def _reasserts(r: dict[str, Any]) -> Erratum | None:
    return Erratum.from_dict(r["erratum"]) if r.get("erratum") else None


def _reasserts_all(r: dict[str, Any]) -> tuple[Erratum, ...]:
    """`errata` when the daemon sends it, else the single `erratum`."""
    if "errata" in r:
        return tuple(Erratum.from_dict(e) for e in r["errata"])
    return (e,) if (e := _reasserts(r)) else ()


def _named(r: dict[str, Any]) -> tuple[Erratum, ...]:
    return tuple(Erratum.from_dict(e) for e in r.get("named") or ())


def _errata_named(ids: Sequence[str]) -> _Req[tuple[Erratum, ...]]:
    if len(ids) > MAX_NAMED_IDS:
        raise WithsayError("bad_request", f"errata_named takes at most {MAX_NAMED_IDS} ids, got {len(ids)}")
    return _Req("errata", {"session": None, "snapshot": False, "ids": list(ids)}, _named)


def _same(r: dict[str, Any]) -> dict[str, Any]:
    return r


def _occurrences(r: dict[str, Any]) -> list[dict[str, Any]]:
    return list(r["occurrences"])


def _hits(r: dict[str, Any]) -> tuple[Hit, ...]:
    return tuple(Hit.from_dict(h) for h in r["hits"])


def _scan(texts: Sequence[str], session: str | None, record: bool, site: str | None) -> _Req[tuple[Hit, ...]]:
    # `site` is left out when not given, so the daemon's default (an output answer) stays what it was.
    params: dict[str, Any] = {"texts": list(texts), "session": session, "record": record}
    return _Req("unlearn_scan", params | ({} if site is None else {"site": site}), _hits)


def _scan_detailed(
    texts: Sequence[str],
    session: str | None,
    record: bool,
    site: str | None,
    versions: Sequence[str],
    scope: str | None,
) -> _Req[ScanResult]:
    params = _scan(texts, session, record, site).params | ({"versions": list(versions)} if versions else {})
    return _Req("unlearn_scan", params | ({} if scope is None else {"scope": scope}), ScanResult.from_dict)


def _receipt_get(receipts: Sequence[str]) -> _Req[dict[str, Any]]:
    return _Req("receipt_get", {"receipts": list(receipts)}, _same)


def _delivery_ack(operation: str, response_sha256: str, sink: str, outcome: str) -> _Req[dict[str, Any]]:
    params = {"operation": operation, "response_sha256": response_sha256, "sink": sink, "outcome": outcome}
    return _Req("delivery_ack", params, _same)


class Client:
    """Blocking client. One lazily opened connection, reused, reconnected once on a broken pipe.

    Construction never touches the network; discovery happens at the first call and on every reconnect.
    Thread-safe: requests on the shared connection are serialised.
    """

    def __init__(self, endpoint: str | os.PathLike[str] | None = None, *, timeout: float = 2.0) -> None:
        self._endpoint = endpoint
        self.timeout = timeout
        self._sock: socket.socket | None = None
        self._file: BinaryIO | None = None
        self._token: str | None = None
        self._profile: str | None = None  # health.profile, read once per connection
        self._capabilities: frozenset[str] | None = None  # health.capabilities, the same way
        self._lock = threading.Lock()
        self._n = 0

    def witness(
        self,
        *,
        claims: list[dict[str, Any]] | None = None,
        text: str | None = None,
        trace: dict[str, Any] | None = None,
        tools: dict[str, str | dict[str, Any]] | None = None,
        harness: str = "sdk",
        session: str | None = None,
        turn: str | None = None,
        agent_id: str | None = None,
        tiers: tuple[int, ...] = (0,),
        sources: list[dict[str, str]] | None = None,
        trace_sources: bool = False,
        min_evidence: str | None = None,
        evidence: str | None = None,
        operation: str | None = None,
        scope: str | None = None,
        timing: bool = False,
    ) -> WitnessResult:
        """`sources`: documents the app supplied, `[{"name": ..., "text": ...}]`; values stated in `text` are
        checked against them (frameworks.md §16). `trace_sources`: the trace's string tool results are sources too;
        they verify a value but contradict one only when the trace is complete (frameworks.md §17 G14). `tools` values
        are `"read" | "write" | "unknown"` or a tool contract object. `min_evidence`: `"E1"` to `"E4"`.
        `evidence="receipt_required"` and `operation` need the `receipt_required` capability, `scope` needs
        `hold_scope`, `timing` asks for `WitnessResult.timing` (frameworks.md §21.2, §21.5)."""
        return self._do(
            _witness(
                claims,
                text,
                trace,
                tools,
                harness,
                session,
                turn,
                agent_id,
                tiers,
                sources,
                trace_sources,
                min_evidence,
                evidence,
                operation,
                scope,
                timing,
            )
        )

    def errata(self, session: str | None = None, *, snapshot: bool = False) -> Errata:
        return self._do(_Req("errata", {"session": session, "snapshot": snapshot}, Errata.from_dict))

    def reasserts(self, text: str, session: str | None = None) -> Erratum | None:
        return self._do(_Req("reasserts", {"text": text, "session": session}, _reasserts))

    def reasserts_all(self, text: str, session: str | None = None) -> tuple[Erratum, ...]:
        """Every active erratum `text` re-asserts, by `erratum_id`; an older daemon names only the first."""
        return self._do(_Req("reasserts", {"text": text, "session": session}, _reasserts_all))

    def errata_named(self, ids: Sequence[str]) -> tuple[Erratum, ...]:
        """The errata `ids` name (at most 64), active or withdrawn; empty when the daemon does not send `named`."""
        return self._do(_errata_named(ids))

    def strike(self, claim_id: str, *, receipt: str | None = None, apply: bool = False) -> dict[str, Any]:
        return self._do(_Req("strike", {"claim_id": claim_id, "receipt": receipt, "apply": apply}, _same))

    def unstrike(self, claim_id: str, reason: str) -> dict[str, Any]:
        return self._do(_Req("unstrike", {"claim_id": claim_id, "reason": reason}, _same))

    def trace(self, claim_id: str) -> list[dict[str, Any]]:
        return self._do(_Req("trace", {"claim_id": claim_id}, _occurrences))

    def scan(
        self, texts: Sequence[str], *, session: str | None = None, record: bool = True, site: str | None = None
    ) -> tuple[Hit, ...]:
        """Withheld markers found in `texts`, with byte ranges. `record=False` appends no receipt. `site` says where
        the texts were seen, which decides the channel and the reply a recorded sighting is signed with: `context`
        or `tool_result` (a rewrite before a model reads it), `write_back` (a refused write) or `output` (a final
        answer). None: the daemon's default, `output`."""
        return self._do(_scan(texts, session, record, site))

    def scan_detailed(
        self,
        texts: Sequence[str],
        *,
        session: str | None = None,
        record: bool = True,
        site: str | None = None,
        versions: Sequence[str] = (),
        scope: str | None = None,
    ) -> ScanResult:
        """`scan`, and whether it saw everything: `complete` is false when the scan was cut (`truncated`) or the guard
        cannot match something (`warnings`). An older daemon's `unknown_op` is raised, never read as no hits.
        `versions` are source versions to match against the tags of active withholdings (`version_hits`); send them
        only to a daemon with the `version_guard` capability, an older one ignores them (frameworks.md §20.1).
        `scope` is the host's hold scope (unlearn.md §21.3), for a daemon with `hold_scope`."""
        return self._do(_scan_detailed(texts, session, record, site, versions, scope))

    def receipt_get(self, receipts: Sequence[str]) -> dict[str, Any]:
        """`{"receipts": {hash: {...}}, "missing": [...]}` for at most 64 receipt hashes (frameworks.md §21.2);
        needs `receipt_required`."""
        return self._do(_receipt_get(receipts))

    def delivery_ack(self, operation: str, response_sha256: str, sink: str, outcome: str) -> dict[str, Any]:
        """Sign what the host reports about one delivery (frameworks.md §21.3); needs `delivery_ack`."""
        return self._do(_delivery_ack(operation, response_sha256, sink, outcome))

    def capabilities(self) -> frozenset[str]:
        """`health.capabilities`, read once per connection; empty, and asked again, when the daemon is unreachable."""
        if self._capabilities is None:
            try:
                self._capabilities = _capabilities_of(self.health())
            except WithsayError:
                return frozenset()
        return self._capabilities

    def health(self) -> dict[str, Any]:
        return self._do(_Req("health", {}, _same))

    def profile(self) -> str:
        """The daemon's defaults profile, `"standard"` or `"strict"` (`health.profile`), read once per connection.
        A daemon without the field, with a value this client does not know, or one that cannot be reached is
        `"standard"`; an unreachable daemon is asked again at the next call."""
        if self._profile is None:
            try:
                self._profile = _profile_of(self.health())
            except WithsayError:
                return "standard"
        return self._profile

    def close(self) -> None:
        with self._lock:
            self._drop()

    def __enter__(self) -> Client:
        return self

    def __exit__(self, *exc: object) -> None:
        self.close()

    def _do(self, req: _Req[T]) -> T:
        return parse(req.convert, self.request(req.op, req.params))

    def request(self, op: str, params: dict[str, Any]) -> dict[str, Any]:
        """Send one raw request and return its `result`."""
        with self._lock:
            for attempt in (0, 1):
                fresh = self._sock is None
                if fresh:
                    self._connect()
                assert self._sock is not None and self._file is not None
                self._n += 1
                rid = str(self._n)
                line = encode(rid, op, params, self._token)
                try:
                    # The daemon may have answered and closed already (busy, unauthorized): still read that reply.
                    with contextlib.suppress(BrokenPipeError, ConnectionResetError):
                        self._sock.sendall(line)
                    reply = self._file.readline(MAX_LINE + 1)
                except TimeoutError as e:
                    self._drop()
                    raise WithsayUnavailable(f"no reply to {op} within {self.timeout}s") from e
                except OSError as e:
                    self._drop()
                    if fresh or attempt:
                        raise WithsayUnavailable(f"{op}: {e}") from e
                    continue
                if not reply.endswith(b"\n"):
                    self._drop()
                    # An idle connection the daemon closed: the request was never read, so resend once.
                    if not reply and not fresh and not attempt:
                        continue
                    raise WithsayUnavailable(f"{op}: connection closed by withsay serve")
                try:
                    return decode(reply, rid)
                except WithsayError as e:
                    if e.code in CLOSING_CODES or e.code == "internal":
                        self._drop()
                    raise
        raise AssertionError("unreachable")

    def _connect(self) -> None:
        ep = discover(self._endpoint)
        try:
            sock = _open_socket(ep)
            sock.settimeout(self.timeout)
        except OSError as e:
            raise WithsayUnavailable(f"cannot connect to withsay serve at {ep.address}: {e}") from e
        self._sock, self._file, self._token = sock, sock.makefile("rb"), ep.token

    def _drop(self) -> None:
        for c in (self._file, self._sock):
            if c is not None:
                c.close()
        self._sock = self._file = None
        self._profile = self._capabilities = None


def _open_socket(ep: Endpoint) -> socket.socket:
    if ep.transport == "tcp":
        return socket.create_connection(ep.host_port(), timeout=CONNECT_TIMEOUT)
    if not hasattr(socket, "AF_UNIX"):
        raise OSError("this platform has no Unix sockets; run withsay serve --tcp")
    sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    sock.settimeout(CONNECT_TIMEOUT)
    try:
        sock.connect(ep.address)
    except OSError:
        sock.close()
        raise
    return sock


class AsyncClient:
    """`Client` with coroutine methods over asyncio streams. Safe to reuse across event loops."""

    def __init__(self, endpoint: str | os.PathLike[str] | None = None, *, timeout: float = 2.0) -> None:
        self._endpoint = endpoint
        self.timeout = timeout
        self._reader: asyncio.StreamReader | None = None
        self._writer: asyncio.StreamWriter | None = None
        self._token: str | None = None
        self._loop: asyncio.AbstractEventLoop | None = None
        self._lock: asyncio.Lock | None = None
        self._profile: str | None = None  # health.profile, read once per connection
        self._capabilities: frozenset[str] | None = None
        self._n = 0

    async def witness(
        self,
        *,
        claims: list[dict[str, Any]] | None = None,
        text: str | None = None,
        trace: dict[str, Any] | None = None,
        tools: dict[str, str | dict[str, Any]] | None = None,
        harness: str = "sdk",
        session: str | None = None,
        turn: str | None = None,
        agent_id: str | None = None,
        tiers: tuple[int, ...] = (0,),
        sources: list[dict[str, str]] | None = None,
        trace_sources: bool = False,
        min_evidence: str | None = None,
        evidence: str | None = None,
        operation: str | None = None,
        scope: str | None = None,
        timing: bool = False,
    ) -> WitnessResult:
        """As `Client.witness`."""
        return await self._do(
            _witness(
                claims,
                text,
                trace,
                tools,
                harness,
                session,
                turn,
                agent_id,
                tiers,
                sources,
                trace_sources,
                min_evidence,
                evidence,
                operation,
                scope,
                timing,
            )
        )

    async def errata(self, session: str | None = None, *, snapshot: bool = False) -> Errata:
        return await self._do(_Req("errata", {"session": session, "snapshot": snapshot}, Errata.from_dict))

    async def reasserts(self, text: str, session: str | None = None) -> Erratum | None:
        return await self._do(_Req("reasserts", {"text": text, "session": session}, _reasserts))

    async def reasserts_all(self, text: str, session: str | None = None) -> tuple[Erratum, ...]:
        """As `Client.reasserts_all`."""
        return await self._do(_Req("reasserts", {"text": text, "session": session}, _reasserts_all))

    async def errata_named(self, ids: Sequence[str]) -> tuple[Erratum, ...]:
        """As `Client.errata_named`."""
        return await self._do(_errata_named(ids))

    async def strike(self, claim_id: str, *, receipt: str | None = None, apply: bool = False) -> dict[str, Any]:
        return await self._do(_Req("strike", {"claim_id": claim_id, "receipt": receipt, "apply": apply}, _same))

    async def unstrike(self, claim_id: str, reason: str) -> dict[str, Any]:
        return await self._do(_Req("unstrike", {"claim_id": claim_id, "reason": reason}, _same))

    async def trace(self, claim_id: str) -> list[dict[str, Any]]:
        return await self._do(_Req("trace", {"claim_id": claim_id}, _occurrences))

    async def scan(
        self, texts: Sequence[str], *, session: str | None = None, record: bool = True, site: str | None = None
    ) -> tuple[Hit, ...]:
        """As `Client.scan`."""
        return await self._do(_scan(texts, session, record, site))

    async def scan_detailed(
        self,
        texts: Sequence[str],
        *,
        session: str | None = None,
        record: bool = True,
        site: str | None = None,
        versions: Sequence[str] = (),
        scope: str | None = None,
    ) -> ScanResult:
        """As `Client.scan_detailed`."""
        return await self._do(_scan_detailed(texts, session, record, site, versions, scope))

    async def receipt_get(self, receipts: Sequence[str]) -> dict[str, Any]:
        """As `Client.receipt_get`."""
        return await self._do(_receipt_get(receipts))

    async def delivery_ack(self, operation: str, response_sha256: str, sink: str, outcome: str) -> dict[str, Any]:
        """As `Client.delivery_ack`."""
        return await self._do(_delivery_ack(operation, response_sha256, sink, outcome))

    async def capabilities(self) -> frozenset[str]:
        """`Client.capabilities`, awaited."""
        if self._capabilities is None:
            try:
                self._capabilities = _capabilities_of(await self.health())
            except WithsayError:
                return frozenset()
        return self._capabilities

    async def health(self) -> dict[str, Any]:
        return await self._do(_Req("health", {}, _same))

    async def profile(self) -> str:
        """`Client.profile`, awaited."""
        if self._profile is None:
            try:
                self._profile = _profile_of(await self.health())
            except WithsayError:
                return "standard"
        return self._profile

    async def close(self) -> None:
        if self._writer is not None and self._loop is asyncio.get_running_loop():
            self._writer.close()
        self._reader = self._writer = None
        self._profile = self._capabilities = None

    async def __aenter__(self) -> AsyncClient:
        return self

    async def __aexit__(self, *exc: object) -> None:
        await self.close()

    async def _do(self, req: _Req[T]) -> T:
        return parse(req.convert, await self.request(req.op, req.params))

    async def request(self, op: str, params: dict[str, Any]) -> dict[str, Any]:
        """Send one raw request and return its `result`."""
        loop = asyncio.get_running_loop()
        if self._loop is not loop:  # streams and locks belong to the loop that made them
            self._loop, self._lock, self._reader, self._writer = loop, asyncio.Lock(), None, None
            self._profile = self._capabilities = None
        assert self._lock is not None
        async with self._lock:
            for attempt in (0, 1):
                fresh = self._writer is None
                if fresh:
                    await self._connect()
                assert self._reader is not None and self._writer is not None
                self._n += 1
                rid = str(self._n)
                line = encode(rid, op, params, self._token)
                try:
                    self._writer.write(line)
                    with contextlib.suppress(BrokenPipeError, ConnectionResetError):
                        await self._writer.drain()
                    reply = await asyncio.wait_for(self._reader.readline(), self.timeout)
                except asyncio.TimeoutError as e:
                    self._drop()
                    raise WithsayUnavailable(f"no reply to {op} within {self.timeout}s") from e
                except (OSError, ValueError) as e:  # ValueError: line over the stream limit
                    self._drop()
                    if fresh or attempt:
                        raise WithsayUnavailable(f"{op}: {e}") from e
                    continue
                if not reply.endswith(b"\n"):
                    self._drop()
                    if not reply and not fresh and not attempt:
                        continue
                    raise WithsayUnavailable(f"{op}: connection closed by withsay serve")
                try:
                    return decode(reply, rid)
                except WithsayError as e:
                    if e.code in CLOSING_CODES or e.code == "internal":
                        self._drop()
                    raise
        raise AssertionError("unreachable")

    async def _connect(self) -> None:
        ep = discover(self._endpoint)
        try:
            if ep.transport == "tcp":
                host, port = ep.host_port()
                conn = asyncio.open_connection(host, port, limit=MAX_LINE + 1)
            elif hasattr(socket, "AF_UNIX"):
                conn = asyncio.open_unix_connection(ep.address, limit=MAX_LINE + 1)
            else:
                raise OSError("this platform has no Unix sockets; run withsay serve --tcp")
            self._reader, self._writer = await asyncio.wait_for(conn, CONNECT_TIMEOUT)
        except (OSError, asyncio.TimeoutError) as e:
            raise WithsayUnavailable(f"cannot connect to withsay serve at {ep.address}: {e}") from e
        self._token = ep.token

    def _drop(self) -> None:
        if self._writer is not None:
            self._writer.close()
        self._reader = self._writer = None
        self._profile = self._capabilities = None
