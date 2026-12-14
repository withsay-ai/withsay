"""The bounded per-session map of the adapters (frameworks.md §20.4, §21.4)."""

from __future__ import annotations

import functools
import hashlib
import threading
from collections import OrderedDict
from collections.abc import Iterator, MutableMapping
from typing import Any, TypeVar

from . import sessions
from .sessions import MAX_SESSIONS as MAX_SESSIONS
from .trace import TraceRecorder

# The Bloom filter of evicted labels: 512 KiB, 4 positions each. It is never emptied, so an evicted label always
# starts partial.
# shortcut: a new label starts partial more often as evictions grow: under 1% up to 200,000, about 14% at 1,000,000.
_BITS = 1 << 22

V = TypeVar("V")


def session_key(scope: str | None, session: str) -> str:
    """The map key of `session` inside the application's `scope`: one label in two scopes is two sessions. A scope
    keys as `scope + "\\x1f" + session`; no unscoped label can read as that."""
    if scope is None:
        return "\x1f" + session if "\x1f" in session else session
    if not scope or "\x1f" in scope:
        raise ValueError("scope must be a non-empty string without \\x1f")
    return f"{scope}\x1f{session}"


def _positions(label: str) -> list[int]:
    digest = hashlib.blake2b(label.encode("utf-8", "surrogatepass"), digest_size=16).digest()
    return [int.from_bytes(digest[n : n + 4], "little") % _BITS for n in range(0, 16, 4)]


def _running(value: object) -> bool:
    return isinstance(value, TraceRecorder) and value._in_flight


class SessionMap(MutableMapping[str, V]):
    """A thread-safe least-recently-used map within the limits of `withsay.sessions`. A `TraceRecorder` stored under a
    label whose recorder was evicted starts partial, since that label's calls are gone. A label never evicted starts
    as given."""

    def __init__(self, maxsize: int | None = None) -> None:
        self._data: OrderedDict[str, V] = OrderedDict()
        self._lock = threading.RLock()
        self._max = maxsize
        self._gone: bytearray | None = None  # made at the first eviction of a recorder
        self._sizes: dict[str, int] = {}  # label -> its recorder's bytes when last measured
        self._total = 0

    def __getitem__(self, key: str) -> V:
        with self._lock:
            value = self._data[key]
            self._data.move_to_end(key)
            return value

    def __setitem__(self, key: str, value: V) -> None:
        with self._lock:
            if key in self._data:
                self._remove(key)
            self._data[key] = value
            if isinstance(value, TraceRecorder):
                if self._was_evicted(key):
                    value.mark_partial()
                value._watch = functools.partial(self._grown, key)
                self._measure(key, value)
            self._fit(key)

    def _grown(self, key: str, rec: TraceRecorder) -> None:
        """A stored recorder changed size. Called without its lock held: the map's lock comes first."""
        with self._lock:
            if self._data.get(key) is rec:
                self._measure(key, rec)
                self._fit(key)

    def _measure(self, key: str, rec: TraceRecorder) -> None:
        self._total += rec.bytes - self._sizes.get(key, 0)
        self._sizes[key] = rec.bytes

    def _fit(self, keep: str) -> None:
        """With the lock held: hold both limits. The least recently used goes first, never `keep` or a running
        recorder while another can go; over the byte limit a running one only loses its oldest calls."""
        max_sessions, max_bytes = sessions.limits()
        while len(self._data) > (self._max or max_sessions):
            idle = (k for k, v in self._data.items() if k != keep and not _running(v))
            self._evict(next(idle, next(iter(self._data))))
        if max_bytes is None:
            return
        while self._total > max_bytes:
            idle = (k for k, v in self._data.items() if k != keep and self._sizes.get(k) and not _running(v))
            if (old := next(idle, None)) is None:
                break
            self._evict(old)
        while self._total > max_bytes:
            key = max(self._sizes, key=self._sizes.__getitem__)
            largest: Any = self._data[key]
            largest._shed(max(0, largest.bytes - (self._total - max_bytes)))
            self._measure(key, largest)

    def _remove(self, key: str) -> V:
        value = self._data.pop(key)
        self._total -= self._sizes.pop(key, 0)
        if isinstance(value, TraceRecorder):
            value._watch = None
        return value

    def _evict(self, key: str) -> None:
        if isinstance(self._remove(key), TraceRecorder):
            self._forget(key)

    def _forget(self, key: str) -> None:
        if self._gone is None:
            self._gone = bytearray(_BITS // 8)
        for p in _positions(key):
            self._gone[p >> 3] |= 1 << (p & 7)

    def _was_evicted(self, key: str) -> bool:
        gone = self._gone
        return gone is not None and all(gone[p >> 3] & (1 << (p & 7)) for p in _positions(key))

    def setdefault(self, key: str, default: V) -> V:
        with self._lock:  # two threads must get the same recorder
            if key not in self._data:
                self[key] = default
            return self[key]

    def pop(self, key: str, *default: Any) -> Any:
        with self._lock:  # two threads may close one session
            return super().pop(key, *default)

    def __delitem__(self, key: str) -> None:
        with self._lock:
            if _running(self._remove(key)):  # its run goes on, unseen by whatever the label gets next
                cut: Any = TraceRecorder()
                cut.mark_partial()
                self[key] = cut  # deleting this one forgets the label

    def clear(self) -> None:
        with self._lock:
            for key in list(self._data):
                del self[key]  # not `popitem` until empty: that would delete the cut traces too

    def __iter__(self) -> Iterator[str]:
        with self._lock:
            return iter(list(self._data))

    def __len__(self) -> int:
        return len(self._data)
