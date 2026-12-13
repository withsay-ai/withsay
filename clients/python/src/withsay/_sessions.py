"""The bounded per-session map of the adapters (frameworks.md §20.4)."""

from __future__ import annotations

import hashlib
import threading
from collections import OrderedDict
from collections.abc import Iterator, MutableMapping
from typing import TypeVar

from .trace import TraceRecorder

MAX_SESSIONS = 1024
# The Bloom filter of evicted labels: 128 KiB, 4 positions each.
# shortcut: never emptied, so false positives (a new label starting partial) grow with evictions, about 1% after
# 100,000 and half after 480,000; rotate two filters if a process ever lives that long.
_BITS = 1 << 20

V = TypeVar("V")


def _positions(label: str) -> list[int]:
    digest = hashlib.blake2b(label.encode("utf-8", "surrogatepass"), digest_size=16).digest()
    return [int.from_bytes(digest[n : n + 4], "little") % _BITS for n in range(0, 16, 4)]


class SessionMap(MutableMapping[str, V]):
    """A thread-safe least-recently-used map. A `TraceRecorder` stored under a label whose recorder was evicted
    starts partial, since that label's calls are gone. A label never evicted starts as given."""

    def __init__(self, maxsize: int = MAX_SESSIONS) -> None:
        self._data: OrderedDict[str, V] = OrderedDict()
        self._lock = threading.RLock()
        self._max = maxsize
        self._gone: bytearray | None = None  # made at the first eviction of a recorder

    def __getitem__(self, key: str) -> V:
        with self._lock:
            value = self._data[key]
            self._data.move_to_end(key)
            return value

    def __setitem__(self, key: str, value: V) -> None:
        with self._lock:
            if isinstance(value, TraceRecorder) and self._was_evicted(key):
                value.mark_partial()
            self._data[key] = value
            self._data.move_to_end(key)
            while len(self._data) > self._max:
                old, dropped = self._data.popitem(last=False)
                if isinstance(dropped, TraceRecorder):
                    if self._gone is None:
                        self._gone = bytearray(_BITS // 8)
                    for p in _positions(old):
                        self._gone[p >> 3] |= 1 << (p & 7)

    def _was_evicted(self, key: str) -> bool:
        gone = self._gone
        return gone is not None and all(gone[p >> 3] & (1 << (p & 7)) for p in _positions(key))

    def setdefault(self, key: str, default: V) -> V:
        with self._lock:  # two threads must get the same recorder
            if key not in self._data:
                self[key] = default
            return self[key]

    def __delitem__(self, key: str) -> None:
        with self._lock:
            del self._data[key]

    def __iter__(self) -> Iterator[str]:
        with self._lock:
            return iter(list(self._data))

    def __len__(self) -> int:
        return len(self._data)
