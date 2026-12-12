"""Session tool-trace recorder producing the normalised trace of frameworks.md §4.1."""

from __future__ import annotations

import contextlib
import json
import math
import threading
from typing import Any

MAX_STR = 4096
MAX_CALLS = 5000
# Leaves room under the 8 MiB request line for the final text and claims.
MAX_TRACE_BYTES = 6 * 1024 * 1024


class TraceRecorder:
    """Thread-safe recorder of one session's tool calls. `seq` follows start order."""

    def __init__(self) -> None:
        self._lock = threading.Lock()
        self._calls: dict[str, dict[str, Any]] = {}
        self._keys: dict[str, list[str]] = {}  # framework call id -> recorded ids, oldest first
        self._seq = 0
        self._partial = False

    def start(self, call_id: str, tool: str, args: Any, *, agent: str | None = None, effect: str | None = None) -> None:
        """Record a call as started. A repeated `call_id` is kept as `<id>#<n>` and makes the trace partial."""
        if isinstance(args, (str, bytes)):
            with contextlib.suppress(ValueError):
                args = json.loads(args)
        args, cut = clean(args)
        tool, agent = _utf8(tool), None if agent is None else _utf8(agent)
        with self._lock:
            key, n = call_id, 1
            while key in self._calls:
                n += 1
                key = f"{call_id}#{n}"
            if key != call_id:  # a reused id: which call an outcome belongs to is a guess
                self._partial = True
            self._keys.setdefault(call_id, []).append(key)
            self._calls[key] = {
                "seq": self._seq, "tool": tool, "args": args, "result": None, "error": None, "effect": effect,
                "pending": True, "truncated": cut, "agent": agent, "id": _utf8(key),
            }  # fmt: skip
            self._seq += 1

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
            call = None if key is None else self._calls[key]
            if call is None:
                self._partial = True
                return
            call.update(result=result, error=error, pending=pending, truncated=call["truncated"] or cut)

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
            size += len(json.dumps(c, ensure_ascii=False).encode("utf-8", "replace"))
            if size > MAX_TRACE_BYTES:
                break
            kept.append(c)
        partial = partial or len(kept) < len(calls)
        return {"coverage": "partial" if partial else "full", "calls": kept[::-1]}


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
