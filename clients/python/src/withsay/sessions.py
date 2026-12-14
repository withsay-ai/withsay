"""The limits of the adapters' session state (frameworks.md §21.4). Each adapter registry keeps them on its own."""

from __future__ import annotations

MAX_SESSIONS = 1024
_limits: tuple[int, int | None] = (MAX_SESSIONS, None)


def configure(max_sessions: int = MAX_SESSIONS, max_bytes: int | None = None) -> None:
    """Set how many session labels a registry keeps and, with `max_bytes`, how much trace JSON
    (`TraceRecorder.bytes`) its recorders hold together. Over a limit the least recently used label whose run is not
    under way is forgotten; with only running ones left, the largest trace drops its oldest calls. A forgotten or cut
    trace is partial from then on. It applies from the next stored or recorded call."""
    global _limits
    if max_sessions < 1 or (max_bytes is not None and max_bytes < 1):
        raise ValueError("max_sessions and max_bytes must be at least 1")
    _limits = (max_sessions, max_bytes)


def limits() -> tuple[int, int | None]:
    return _limits
