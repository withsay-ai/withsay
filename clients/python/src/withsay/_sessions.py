"""The bounded per-session map of the adapters (frameworks.md §20.4)."""

from __future__ import annotations

import threading
from collections import OrderedDict
from collections.abc import Iterator, MutableMapping
from typing import TypeVar

from .trace import TraceRecorder

MAX_SESSIONS = 1024

V = TypeVar("V")


class SessionMap(MutableMapping[str, V]):
    """A thread-safe least-recently-used map. Once it has evicted, a `TraceRecorder` stored with `map[key] = rec`
    starts partial: the label may have had calls that are gone. `insert` stores one as it is."""

    def __init__(self, maxsize: int = MAX_SESSIONS) -> None:
        self._data: OrderedDict[str, V] = OrderedDict()
        self._lock = threading.RLock()
        self._max = maxsize
        self._evicted = False

    def __getitem__(self, key: str) -> V:
        with self._lock:
            value = self._data[key]
            self._data.move_to_end(key)
            return value

    def __setitem__(self, key: str, value: V) -> None:
        with self._lock:
            if self._evicted and isinstance(value, TraceRecorder):
                value.mark_partial()
            self.insert(key, value)

    def insert(self, key: str, value: V) -> None:
        with self._lock:
            self._data[key] = value
            self._data.move_to_end(key)
            while len(self._data) > self._max:
                self._data.popitem(last=False)
                self._evicted = True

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
