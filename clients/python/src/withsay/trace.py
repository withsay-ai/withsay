"""Session tool-trace recorder producing the normalised trace of frameworks.md §4.1."""

from __future__ import annotations

import contextlib
import json
import math
import threading
from collections.abc import Callable
from typing import Any

from .claims import REPORT_COMPLETION_NAME
from .protected import daemon_name

MAX_STR = 4096
MAX_CALLS = 5000
# Leaves room under the 8 MiB request line for the final text and claims.
MAX_TRACE_BYTES = 6 * 1024 * 1024


class TraceRecorder:
    """Thread-safe recorder of one session's tool calls. `seq` follows start order.

    It holds at most `max_calls` calls and `max_bytes` of their JSON (frameworks.md §20.4): past either bound the oldest
    finished call is dropped, the oldest of all when none has finished, and the trace is partial from then on."""

    def __init__(self, max_calls: int = MAX_CALLS, max_bytes: int = MAX_TRACE_BYTES) -> None:
        self.max_calls, self.max_bytes = max_calls, max_bytes
        self._sizes: dict[str, tuple[str, int]] = {}  # recorded id -> (framework call id, JSON bytes)
        self._bytes = 0
        self._lock = threading.Lock()
        self._calls: dict[str, dict[str, Any]] = {}
        self._keys: dict[str, list[str]] = {}  # framework call id -> recorded ids, oldest first
        self._seq = 0
        self._partial = False
        self._runs: set[object] = set()  # the runs under way that record here (§21.4)
        self._watch: Callable[[TraceRecorder], None] | None = None  # the session map that counts these bytes

    @property
    def bytes(self) -> int:
        """The JSON bytes of the calls held."""
        return self._bytes

    @property
    def _in_flight(self) -> bool:
        return bool(self._runs)

    def _begin_run(self, run: object) -> None:
        with self._lock:
            self._runs.add(run)

    def _end_run(self, run: object) -> None:
        with self._lock:
            self._runs.discard(run)

    def _resized(self) -> None:
        """Without the lock held."""
        if (watch := self._watch) is not None:
            watch(self)

    def start(self, call_id: str, tool: str, args: Any, *, agent: str | None = None, effect: str | None = None) -> None:
        """Record a call as started. A repeated `call_id` is kept as `<id>#<n>` and makes the trace partial."""
        if isinstance(args, (str, bytes)):
            with contextlib.suppress(ValueError):
                args = json.loads(args)
        args, cut = clean(args)
        tool, agent = _utf8(tool), None if agent is None else _utf8(agent)
        with self._lock:
            key = self._new_key(call_id)
            self._calls[key] = {
                "seq": self._seq, "tool": tool, "args": args, "result": None, "error": None, "effect": effect,
                "pending": True, "truncated": cut, "agent": agent, "id": _utf8(key),
            }  # fmt: skip
            self._seq += 1
            self._bound(key, call_id)
        self._resized()

    def _new_key(self, call_id: str) -> str:
        """With the lock held: the id a new call with `call_id` is recorded under."""
        key, n = call_id, 1
        while key in self._calls:
            n += 1
            key = f"{call_id}#{n}"
        if key != call_id:  # a reused id: which call an outcome belongs to is a guess
            self._partial = True
        self._keys.setdefault(call_id, []).append(key)
        return key

    def _absorb(self, other: TraceRecorder) -> None:
        """Append `other`'s calls after this recorder's, in their order, and take on its partial state. Its reports
        stay out: the user never saw them, and a later turn without a report would be checked against them."""
        with other._lock:
            calls = [
                (other._sizes[key][0], dict(call))
                for key, call in other._calls.items()
                if daemon_name(call["tool"]) != REPORT_COMPLETION_NAME  # as `decide` finds the report
            ]
            partial = other._partial
        with self._lock:
            for call_id, call in calls:
                key = self._new_key(call_id)
                self._calls[key] = {**call, "seq": self._seq, "id": _utf8(key)}
                self._seq += 1
                self._bound(key, call_id)
            self._partial = self._partial or partial
        self._resized()

    def end(self, call_id: str, *, result: Any = None, error: str | None = None, pending: bool = False) -> None:
        """Record a call's outcome: the oldest still-pending call with this id, else its latest one.
        An id never started means calls were missed: the trace becomes partial."""
        result, cut = clean(result)
        if error is not None:
            error, error_cut = clean(error)
            cut = cut or error_cut
        with self._lock:
            keys = self._keys.get(call_id, [])
            key = next((k for k in keys if self._calls[k]["pending"]), keys[-1] if keys else None)
            if key is None:
                self._partial = True
                return
            call = self._calls[key]
            call.update(result=result, error=error, pending=pending, truncated=call["truncated"] or cut)
            self._bound(key, call_id)
        self._resized()

    def mark_ambiguous(self, call_id: str) -> None:
        """The latest call with `call_id` got no reply: whether it happened is not known (frameworks.md §21.3)."""
        with self._lock:
            if keys := self._keys.get(call_id):
                self._calls[keys[-1]]["ambiguous"] = True
                self._bound(keys[-1], call_id)
            else:
                self._partial = True
        self._resized()

    def _bound(self, key: str, call_id: str) -> None:
        """With the lock held: re-measure the call at `key`, then drop calls while over either bound."""
        size = _size(self._calls[key])
        self._bytes += size - self._sizes.get(key, (call_id, 0))[1]
        self._sizes[key] = call_id, size
        while self._calls and (len(self._calls) > self.max_calls or self._bytes > self.max_bytes):
            self._drop_oldest()

    def _drop_oldest(self) -> None:
        """With the lock held."""
        oldest = next((k for k, c in self._calls.items() if not c["pending"]), next(iter(self._calls)))
        del self._calls[oldest]
        owner, gone = self._sizes.pop(oldest)
        self._bytes -= gone
        self._keys[owner].remove(oldest)
        if not self._keys[owner]:
            del self._keys[owner]
        self._partial = True

    def _shed(self, max_bytes: int) -> None:
        """Drop the oldest calls until at most `max_bytes` are held: the session map's budget."""
        with self._lock:
            while self._calls and self._bytes > max_bytes:
                self._drop_oldest()

    def mark_partial(self) -> None:
        with self._lock:
            self._partial = True

    def snapshot(self) -> dict[str, Any]:
        """The §4.1 trace. Calls never ended are pending; the oldest calls are dropped past the size limits."""
        with self._lock:
            calls = [dict(c) for c in self._calls.values()]
            partial = self._partial
        kept: list[dict[str, Any]] = []
        size = 0
        for c in reversed(calls[-MAX_CALLS:]):
            size += _size(c)
            if size > MAX_TRACE_BYTES:
                break
            kept.append(c)
        partial = partial or len(kept) < len(calls)
        return {"coverage": "partial" if partial else "full", "calls": kept[::-1]}


def _size(call: dict[str, Any]) -> int:
    return len(json.dumps(call, ensure_ascii=False).encode("utf-8", "replace"))


def clean(value: Any) -> tuple[Any, bool]:
    """A JSON-safe copy of `value` with every string cut to 4096 chars and made valid UTF-8 (a lone surrogate
    becomes "?"), and whether anything was cut."""
    cut = False

    def walk(x: Any) -> Any:
        nonlocal cut
        if isinstance(x, str):
            if len(x) > MAX_STR:
                cut = True
                x = x[:MAX_STR]
            return _utf8(x)
        if x is None or isinstance(x, (bool, int)):
            return x
        if isinstance(x, float):
            return x if math.isfinite(x) else str(x)
        if isinstance(x, dict):
            return {_utf8(str(k)): walk(v) for k, v in x.items()}
        if isinstance(x, (list, tuple)):
            return [walk(v) for v in x]
        if isinstance(x, bytes):
            return walk(x.decode("utf-8", "replace"))
        if callable(getattr(x, "model_dump", None)):  # pydantic objects from framework tool results
            return walk(x.model_dump(mode="json"))
        return walk(str(x))

    return walk(value), cut


def _utf8(s: str) -> str:
    """`s` with lone surrogates replaced: they cannot be encoded, so the request would never be sent."""
    return s if s.isascii() else s.encode("utf-8", "replace").decode("utf-8")
