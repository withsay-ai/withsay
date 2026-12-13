"""Mem0 connector (frameworks.md §14.5): strike memories that repeat an active erratum, undo, refuse write-back.

Duck-typed: works with `mem0.Memory` and `mem0.MemoryClient` (sync, tested with mem0ai 2.2.1) and never imports
`mem0` (importing it writes `~/.mem0` and turns telemetry on). A memory matches when the daemon's `reasserts`
finds an active erratum in its text.

Limits:
1. The match is `reasserts` (exact or near-exact). With `infer=True` Mem0's LLM rewrites facts before storing them,
   so a paraphrase is caught neither by `add` nor by `strike`.
2. Mem0's own consolidation may rewrite a struck memory. Re-run `strike`; it is idempotent.
3. Struck memories stay retrievable on purpose: the model sees the marker next to the erratum.
4. `memory.update(...)` called directly is not guarded; only `Mem0Connector.add` is.
5. A strike here is not a ledger receipt (F32). The trail is Mem0's own `history()` plus the `withsay_*` metadata
   keys; `policy.strike` is not consulted, and `apply=True` is the caller's consent.
6. Errata whose excerpt is stored hashed (a hashing privacy setting) are never matched by `reasserts`.
7. A memory restating several errata is struck under all of them (`withsay_corrections`); `undo` withdraws one
   correction and re-renders the memory with the rest while any still applies. A daemon that does not send every
   correction (`reasserts_all`) strikes under one, and the report line says so.
8. A write waits when its check was cut or did not run in full only with `on_incomplete="stop"` (`WithsayIncomplete`);
   the default `"proceed"` writes as before, unless the daemon reports `profile: strict`, which makes `"stop"` the
   default; an explicit argument wins.
   `strict` keeps its meaning: it re-raises daemon errors.

Withholding (`withsay.unlearn`): `locate`, `remove`, `restore` and `reprobe` make the connector a channel
`store:mem0:<id>`. `remove` writes the daemon's placeholder with `memory.update` and the metadata key
`withsay_withheld`, or, with `act="delete"`, calls `memory.delete` (this store only). What it cannot reach:
Mem0's `history` rows keep `old_memory` (the connector never edits them), a consolidation may rewrite the item, and an
`update` or `delete` that raises (an immutable memory) is reported `unknown`: `reconcile` reads what is there.
Compare-and-set is read, compare with what `locate` returned, write, read back; a write landing between the read and
the write is still lost. `restore` puts the original text back with the memory's current metadata minus
`withsay_withheld`, so a key a person edited during the hold is kept and the outcome names it; OSS `update` merges
metadata and cannot drop a key, so `withsay_withheld` stays and the outcome says so. A deleted memory is re-added with
`infer=False` under a new id (`restored_new_id`) with the metadata key `withsay_restored` ("W-0042#3"): an earlier
restore that was not reported is found by it and nothing is added twice (a scan cut by `limit` can miss it).
`reprobe` runs `search=` (default `memory.search(query, filters=...)`) and never sets `complete`.
"""

from __future__ import annotations

from collections.abc import Callable, Iterable, Iterator, Mapping, Sequence
from dataclasses import dataclass, field, replace
from typing import Any

from ._strike import (
    META_ERRATUM,
    META_ORIGINAL,
    META_RECEIPT,
    META_STRUCK,
    META_WITHHELD,
    NO_PRECONDITION,
    OnIncomplete,
    WithsayStruck,
    check_guard_scope,
    check_on_incomplete,
    decide_undo,
    held_by_another,
    intact,
    join_notes,
    one_per_item,
    ordered,
    placeholder_of,
    refuse,
    report_conflicts,
    restore_meta,
    route_version,
    struck_meta,
    struck_text,
    tag_of,
    undo_candidate,
    unsupported,
    version_of,
    versions_of,
    why,
)
from .client import Client
from .revocation import retrieval_route
from .unlearn import Item, Original, Outcome, Pending, Read, Scan

TESTED_WITH = "mem0ai 2.2.1"
PAGE_SIZE = 100  # platform get_all page size
META_RESTORED = "withsay_restored"  # on a re-added memory: the withholding and action it puts back


@dataclass(frozen=True)
class Mem0Change:
    memory_id: str
    erratum_id: str
    receipt: str
    before: str
    after: str
    applied: bool
    skipped: str | None  # why it was, or in a dry run would be, left as it was
    note: str | None = None  # a limit of the daemon that applies to this line


@dataclass(frozen=True)
class Mem0Report:
    changes: tuple[Mem0Change, ...]
    scanned: int
    complete: bool  # False when `limit` cut the scan
    conflicts: Mapping[str, int] = field(default_factory=dict)  # as `withsay._strike.Report`
    replan: str | None = None


@dataclass(frozen=True)
class _Item:
    id: str
    text: str
    meta: dict[str, Any]


class Mem0Connector:
    """Strike, undo and write-back refusal for one Mem0 scope (`filters`) and one withsay `session`.

    `filters` is passed to Mem0 unchanged (Mem0 requires one of `user_id`, `agent_id`, `run_id` in it) and bounds
    what a strike can touch. `session` is the withsay session whose errata apply; `None` means every active erratum
    of the ledger root. `limit` bounds a scan; `strict` makes `add` raise instead of failing open;
    `on_incomplete="stop"` makes `add` raise `WithsayIncomplete` when the check of the text was cut or did not
    run in full.

    For `withsay.unlearn`: `name` is the channel name (`store:<name>`; default `mem0:<the first value in filters>`)
    and `search` the caller's own retrieval (`query -> results`, each a dict with `id` and `memory`).

    `single_writer=True` assumes that nothing else writes these items between the connector's read and its write: the
    store offers no atomic precondition. With False, `strike`, `undo` and `remove` are `skipped` and `restore`
    `not_restored`, and `SUPPORT["writers"]` is `"refused"`; `add` is unchanged (frameworks.md §21.1).

    `guard_scope` is the host's hold scope (unlearn.md §21.3), sent with every guarded write: declared by the host; not
    authenticated. Take it from trusted configuration, never from user input.
    """

    def __init__(
        self,
        memory: Any,
        *,
        filters: dict[str, Any],
        session: str | None,
        client: Client | None = None,
        platform: bool | None = None,
        limit: int = 10_000,
        strict: bool = False,
        on_incomplete: OnIncomplete | None = None,
        name: str | None = None,
        search: Callable[[str], Iterable[Any]] | None = None,
        single_writer: bool = True,
    guard_scope: str | None = None,
    ) -> None:
        if limit < 1:
            raise ValueError("limit must be at least 1")
        check_on_incomplete(on_incomplete)
        self.on_incomplete: OnIncomplete | None = on_incomplete
        check_guard_scope(guard_scope)
        self.guard_scope = guard_scope
        self.channel = "store:" + (name or f"mem0:{next((str(v) for v in filters.values() if v), 'scope')}")[:100]
        self.can: tuple[str, ...] = ("placeholder", "delete")
        self.not_reached: tuple[str, ...] = (  # what `plan` prints beside this channel (unlearn.md §10.2)
            "Mem0 history rows keep the old text (old_memory)",
            "a consolidation may rewrite the memory",
        )
        self._search = search or self._native_search
        self._located: dict[str, _Item] = {}
        self.memory = memory
        self.filters = filters
        self.session = session
        self.client = client or Client()
        self.platform = type(memory).__module__.startswith("mem0.client") if platform is None else platform
        self.limit = limit
        self.strict = strict
        self.single_writer = single_writer
        self.SUPPORT: Mapping[str, str] = {"writers": "single-writer-assumed" if single_writer else "refused"}

    def strike(self, *, apply: bool = False) -> Mem0Report:
        """Mark every memory that repeats an active erratum. A dry run (`apply=False`) only reports.

        Never deletes. Raises on a daemon failure; a memory whose `update` raises is reported as skipped.
        """
        items, scanned, complete = self._scan()
        changes: list[Mem0Change] = []
        for it in items:
            if intact(it.text, it.meta):  # already struck; a struck memory Mem0 rewrote since is checked again
                continue
            found = ordered(self.client.reasserts_all(it.text, self.session))
            if not found:
                continue
            e = found[0]
            after = struck_text(it.text, found)
            skipped = None if self.single_writer else NO_PRECONDITION  # a dry run names the refusal too
            if apply:
                skipped = self._update(it.id, after, struck_meta(it.meta, it.text, found))
            applied = apply and skipped is None
            changes.append(Mem0Change(it.id, e.erratum_id, e.receipt, it.text, after, applied, skipped))
        return self._noted(changes, scanned, complete)

    def undo(self, erratum_id: str | None = None) -> Mem0Report:
        """Take back one correction at a time. With `erratum_id`, that correction is withdrawn from the memories struck
        under it; without, every correction that is no longer active. A memory that still re-asserts a correction
        is rendered again with the rest and stays marked; otherwise its original text goes back byte-identical and
        the flag is set false. A memory changed since the strike is skipped as `"changed"`. Raises on a daemon
        failure."""
        items, scanned, complete = self._scan()
        active = {e.erratum_id for e in self.client.errata(None).items} if erratum_id is None else set()
        todo = [i for i in items if i.meta.get(META_STRUCK) is True and undo_candidate(i.meta, erratum_id, active)]
        one = one_per_item(self.client) if todo else None
        changes: list[Mem0Change] = []
        for it in todo:
            eid, receipt = str(it.meta.get(META_ERRATUM)), str(it.meta.get(META_RECEIPT) or "")
            u = decide_undo(self.client, self.session, it.text, it.meta, erratum_id, active, single=one is not None)
            note = join_notes(u.note, one)
            if u.state == "changed":
                changes.append(Mem0Change(it.id, eid, receipt, it.text, it.text, False, "changed", note))
                continue
            skipped = self._update(it.id, u.text, {**it.meta, **u.flags})
            changes.append(Mem0Change(it.id, eid, receipt, it.text, u.text, skipped is None, skipped, note))
        return Mem0Report(tuple(changes), scanned, complete, **report_conflicts("undo", changes))

    def _noted(self, changes: list[Mem0Change], scanned: int, complete: bool) -> Mem0Report:
        """The report, with the daemon's one-correction limit on every line when it has it."""
        note = one_per_item(self.client) if changes else None
        noted = tuple(replace(c, note=join_notes(c.note, note)) for c in changes)
        return Mem0Report(noted, scanned, complete, **report_conflicts("strike", changes))

    def add(self, messages: Any, **kwargs: Any) -> Any:
        """`memory.add(messages, **kwargs)`, refused with `WithsayStruck` when a message re-asserts an erratum or
        repeats withheld content, or `metadata["source_version"]` is a withheld tag.

        A daemon failure logs one warning per process and adds anyway, unless `strict`.
        """
        versions, malformed = versions_of(kwargs.get("metadata"))
        refuse(
            self.client, _texts(messages), self.session, strict=self.strict, on_incomplete=self.on_incomplete,
            versions=versions, malformed_version=malformed, scope=self.guard_scope,
        )  # fmt: skip
        return self.memory.add(messages, **kwargs)

    # -- withsay.unlearn connector interface (design unlearn.md §10.2)

    def locate(self) -> Scan:
        """Read the scope again, as it is now. `complete` is false when `limit` cut the scan. A string
        `source_version` in a memory's metadata is `Item.source_version`, the tag a plan finds a memory by."""
        items, _, complete = self._scan()
        self._located = {it.id: it for it in items}
        return Scan(tuple(Item(it.id, it.text, version_of(it.meta), dict(it.meta)) for it in items), complete)

    def remove(self, action: Pending) -> Outcome:
        """Placeholder (`memory.update`) or delete (`memory.delete`), only if the memory still has the text `locate`
        returned for it; the outcome carries the text read back after the write."""
        if (refused := unsupported(self.can, action)) is not None:
            return refused
        if not self.single_writer:
            return Outcome("skipped", why=NO_PRECONDITION)
        seen = self._located.get(action.locator)
        if seen is None:
            return Outcome("skipped", why="the memory was not in the last locate")
        try:  # before the first write: an error here means nothing changed
            now = self._get(action.locator)
        except Exception as e:
            return Outcome("failed", why=why(e))
        if now is None or now.text != seen.text:
            return Outcome("skipped", why="changed")
        if (other := held_by_another(now.text, action)) and "restore_coverage" in self.client.capabilities():
            return Outcome("skipped", why=f"already withheld by {other}")  # §21.2: the first placeholder stays
        try:  # from the write on, the outcome may be unknown (unlearn.md §21.1)
            if action.act == "delete":
                self.memory.delete(action.locator)
                if self._get(action.locator) is not None:
                    return Outcome("unknown", why="the memory is still there after delete")
                return Outcome("applied")
            meta = {**now.meta, META_WITHHELD: tag_of(action.placeholder)}
            self.memory.update(action.locator, text=action.placeholder, metadata=meta)
            back = self._get(action.locator)
        except Exception as e:
            return Outcome("unknown", why=why(e))
        return Outcome("applied", readback=back.text if back else None)

    def restore(self, action: Pending, original: Original) -> Outcome:
        """Put `original` back only if the memory still holds exactly the placeholder (a deleted one is re-added with
        `infer=False` and gets a new id). A memory that already holds the original is `restored` without a write."""
        if not self.single_writer:
            return Outcome("not_restored", why=NO_PRECONDITION)
        try:
            now = self._get(action.locator)
            if action.act == "delete":
                if now is not None:
                    return Outcome("not_restored", why="the id exists again")
                tag = tag_of(action.placeholder)  # an earlier restore may have added it and not been reported
                found = self._scan()[0] if tag else []
                added = [i for i in found if i.meta.get(META_RESTORED) == tag and i.text == original.text]
                if added:
                    return Outcome("restored_new_id", readback=added[0].text, new_id=added[0].id)
            else:
                if now is not None and now.text == original.text:  # an earlier call wrote and was not reported
                    return Outcome("restored", readback=now.text)
                tag = None if now is None else now.meta.get(META_WITHHELD)
                if now is None or now.text != placeholder_of(tag) or action.placeholder not in (None, now.text):
                    why_not = "changed since it was withheld" if now else "the memory is absent"
                    return Outcome("not_restored", why=why_not)
                meta, kept = restore_meta(now.meta, original.metadata)
        except Exception as e:
            return Outcome("not_restored", why=why(e))
        try:
            if action.act == "delete":
                return self._readd(original, tag_of(action.placeholder))
            self.memory.update(action.locator, text=original.text, metadata=meta)
            back = self._get(action.locator)
        except Exception as e:
            return Outcome("unknown", why=why(e))
        # OSS `update` merges metadata and cannot drop a key (framework-apis/mem0.md): say so.
        stays = (
            f"{META_WITHHELD} stays in the metadata: this store cannot drop a key"
            if META_WITHHELD in (back.meta if back else ())
            else None
        )
        return Outcome("restored", readback=back.text if back else None, why=join_notes(kept, stays))

    def read(self, action: Pending) -> Read:
        """What Mem0 holds under the locator's id now, for `reconcile`."""
        raw = self._raw(action.locator)
        if raw is None:
            return Read(False)
        text = raw.get("memory")
        return Read(True, text if isinstance(text, str) else None)

    def reprobe(self, queries: Sequence[str]) -> Mapping[str, Any]:
        """A retrieval route from `search`; `complete` is never set (the connector cannot vouch for top-k)."""
        return retrieval_route(
            self.channel,
            self._search,
            queries,
            id=lambda r: str(r["id"]),
            text=lambda r: r.get("memory"),
            version=lambda r: route_version(r.get("metadata")),
        )

    def _native_search(self, query: str) -> Iterable[Any]:
        res = self.memory.search(query, filters=self.filters)
        return list(res["results"] if isinstance(res, dict) else res)

    def _get(self, memory_id: str) -> _Item | None:
        raw = self._raw(memory_id)
        found = _items([raw]) if raw is not None else []
        return found[0] if found else None

    def _raw(self, memory_id: str) -> dict[str, Any] | None:
        """The memory as Mem0 returns it, or None when there is none."""
        try:
            raw = self.memory.get(memory_id)
        except Exception as e:  # the platform client raises on a missing id (u: which class); OSS returns None
            if "not found" not in str(e).lower() and "notfound" not in type(e).__name__.lower():
                raise
            return None
        return raw if isinstance(raw, dict) else None

    def _readd(self, original: Original, tag: str | None) -> Outcome:
        """Re-add a deleted memory, verbatim, marked with the action so a retry finds it; bypasses the guarded `add`
        (the text is the one being put back)."""
        ident = {k: v for k, v in self.filters.items() if k in ("user_id", "agent_id", "run_id") and isinstance(v, str)}
        meta = {**original.metadata, **({META_RESTORED: tag} if tag else {})}
        res = self.memory.add([{"role": "user", "content": original.text}], infer=False, metadata=meta, **ident)
        results = res.get("results") if isinstance(res, dict) else res
        new_id = str(results[0]["id"]) if isinstance(results, list) and results and "id" in results[0] else None
        back = self._get(new_id) if new_id else None
        if new_id is None or back is None:
            return Outcome("unknown", why="the memory was added but its new id could not be read back")
        return Outcome("restored_new_id", readback=back.text, new_id=new_id)

    def _scan(self) -> tuple[list[_Item], int, bool]:
        """The memories with text among up to `limit` items of the scope, the item count, and whether that was all
        of them. Never a bare `get_all`."""
        raw: list[Any] = []
        if not self.platform:
            raw += self.memory.get_all(filters=self.filters, top_k=self.limit)["results"]
            return _items(raw), len(raw), len(raw) < self.limit
        page = 1
        while True:
            res = self.memory.get_all(filters=self.filters, page=page, page_size=PAGE_SIZE)
            results = res.get("results") if isinstance(res, dict) else None
            if not isinstance(results, list):  # an unexpected response must not read as an empty, complete scope
                raise TypeError(f"Mem0 get_all returned no results list: {type(res).__name__}")
            raw += results
            if len(raw) >= self.limit:
                return _items(raw[: self.limit]), self.limit, False
            if not results or not res.get("next"):
                return _items(raw), len(raw), True
            page += 1

    def _update(self, memory_id: str, text: str, metadata: dict[str, Any]) -> str | None:
        """`memory.update` for `strike` and `undo`; why nothing was written, or the error message (≤ 200 chars) when it
        raises (immutable, deleted, network)."""
        if not self.single_writer:
            return NO_PRECONDITION
        try:
            self.memory.update(memory_id, text=text, metadata=metadata)
        except Exception as e:
            return (str(e) or type(e).__name__)[:200]
        return None


def _items(raw: list[Any]) -> list[_Item]:
    out: list[_Item] = []
    for item in raw:
        text, meta = item.get("memory"), item.get("metadata") or {}
        if isinstance(text, str) and text:
            out.append(_Item(str(item["id"]), text, dict(meta)))
    return out


def _texts(messages: Any) -> Iterator[str]:
    """What Mem0 would store: a `str`, or the `content` of each non-system message (a `dict` or a `list`)."""
    if isinstance(messages, str):
        yield messages
        return
    for m in [messages] if isinstance(messages, dict) else messages if isinstance(messages, list) else []:
        if isinstance(m, dict) and m.get("role") != "system" and isinstance(m.get("content"), str):
            yield m["content"]


__all__ = [
    "META_ERRATUM",
    "META_ORIGINAL",
    "META_RECEIPT",
    "META_STRUCK",
    "META_WITHHELD",
    "TESTED_WITH",
    "Mem0Change",
    "Mem0Connector",
    "Mem0Report",
    "WithsayStruck",
]
