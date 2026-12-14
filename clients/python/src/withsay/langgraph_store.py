"""LangGraph Store connector (frameworks.md §15.5, F39): strike stored items that repeat an active erratum, undo,
refuse write-back.

Duck-typed over any `langgraph.store.base.BaseStore` through its sync methods (tested with langgraph-checkpoint
4.3.2) and never imports `langgraph`. An item's value is a free-form dict, so the caller names where the memory text
is (`text_key`: a top-level key, or a dotted path through nested dicts); the four `withsay_*` flags are written at
the top level of the value. An item matches when the daemon's `reasserts` finds an active erratum in its text.

Versions (frameworks.md §20.1): `put` also sends the value's top-level `source_version`, so a write tagged with a
withheld source is refused even when its text holds no marker. The match is by tag, across every namespace. A hold
declared between the check and the write is not refused: under `on_incomplete="stop"` `put` checks again after the write
and raises, naming the item that was written; under `"proceed"` it is not seen.

Limits:
0. While an item is struck, its value carries the original claim under `withsay_original` (F39 d): render
   `text_key` to the model, not the whole value, and give an indexed store an explicit field list so the flags
   are not embedded. On a store with an index, each connector `put` re-embeds the item through the store's own
   embedder; withsay calls no model.
1. Only `LangGraphStoreConnector.put` is guarded: `store.put` / `aput` / `batch` called directly, and the store
   handed to a graph (`compile(store=...)`), are not (F39 c).
2. A re-`put` cannot reproduce the `index` an item was first stored with: every connector write uses the
   connector's `index` (F39 b). Every connector `put` omits `ttl`, which means the store's default TTL: on a store
   with a default TTL, an item stored with `ttl=None` (never expires) gets that default on a strike or undo, and the
   store may later delete it. Do not strike on a store configured with a TTL until you have checked this for it.
3. Sync only: `asearch` / `aput` are not used; calling this from inside a running event loop on an async-only store
   is untested. With `index=False`, `InMemoryStore` keeps the item's earlier vectors (read in its source).
4. The flags are ordinary value keys: they show up in `filter` matches and to anything that reads the value.
5. One `text_key` per connector; make one connector per value shape.
6. Struck items stay retrievable on purpose; a strike is not a ledger receipt (F32); errata with hashed excerpts
   never match; an item restating several errata is struck under all of them, and `undo` takes back one correction
   at a time (§14.5 limits 3, 5, 6, 7). A daemon that does not send every correction strikes under one, and the
   report line says so.
7. Each write first re-reads the item with `store.get` and skips it as `"changed"` if it is gone or its value
   differs from the scan. `get` then `put` is not atomic: a write landing between the two is still overwritten,
   unless `compare_and_set` is given.

Conditional writes (frameworks.md §20.3): `BaseStore` has none. `compare_and_set(namespace, key, expected, value,
index) -> bool`, supplied by the caller for a store that can do it atomically against every writer, carries every
write of `strike`, `undo`, `remove` and `restore`. `expected` is the item object `search` or `get` returned (compare
its revision, for example `updated_at`, not its value), or None for "the key must be absent"; `value` None deletes.
False writes nothing and is reported as a conflict (`"changed"` for `strike` and `undo`). `require_conditional=True`
without it makes all four refuse to write, and `SUPPORT["writers"]` `"refused"`. A writer that goes around
`compare_and_set` is not excluded.
`LangGraphStoreConnector.enforced(store, compare_and_set=…)` is the strict form for a shared store (§21.1). `SUPPORT` on
the instance says what this connector can do; `"fixture-only"` was proven against fakes, not a live store.

Withholding (`withsay.unlearn`): `locate`, `remove`, `restore` and `reprobe` make the connector a channel
`store:langgraph:<namespace>`. An item's locator is its namespace labels (`%` and `/` escaped) joined by `.`, then
`/`, then the key. `remove` re-`put`s the value with `text_key` set to the daemon's placeholder and the top-level key
`withsay_withheld`, or, with `act="delete"`, calls `store.delete` (this store only); `restore` `put`s the item's
current value with the original text back at `text_key` and `withsay_withheld` dropped, so a key a person edited
during the hold is kept and the outcome names it, and a deleted item comes back under the same key as it was.
Not reached: a store a graph writes through directly, the store's own history or backups, and
the vector of an indexed item the store did not re-embed (`index=False` keeps the earlier one). Without
`compare_and_set`, the compare-and-set is `get` then `put`, not atomic (limit 7). `reprobe` runs `search=` (default
`store.search(namespace, query=...)`) and never sets `complete`.
"""

from __future__ import annotations

import copy
from collections.abc import Callable, Iterable, Mapping, Sequence
from dataclasses import dataclass, replace
from typing import Any

from ._proto import WithsayError, WithsayIncomplete
from ._strike import (
    META_ERRATUM,
    META_ORIGINAL,
    META_RECEIPT,
    META_STRUCK,
    META_WITHHELD,
    Change,
    OnIncomplete,
    Report,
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
    stop_on_incomplete,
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

TESTED_WITH = "langgraph-checkpoint 4.3.2"
PAGE_SIZE = 100  # search page size; the store's default (10) is never relied on
CompareAndSet = Callable[[tuple[str, ...], str, Any, dict[str, Any] | None, Any], bool]
_NO_CONDITIONAL = "this store offers no conditional write"
_CONFLICT = "conflict: changed since it was read"
_RECREATED = "recreated by another writer after the delete"


def _loc(namespace: tuple[str, ...], key: str) -> str:
    """The locator of an item: labels (`%` and `/` escaped) joined by `.`, `/`, the key. A label holds no `.`."""
    return ".".join(n.replace("%", "%25").replace("/", "%2F") for n in namespace) + "/" + key


def _unloc(locator: str) -> tuple[tuple[str, ...], str]:
    ns, _, key = locator.partition("/")
    return tuple(n.replace("%2F", "/").replace("%25", "%") for n in ns.split(".")), key


@dataclass(frozen=True)
class _Item:
    namespace: tuple[str, ...]
    key: str
    value: dict[str, Any]
    text: str
    raw: Any = None  # the store's own item, what `compare_and_set` compares against

    @property
    def id(self) -> str:
        return ".".join(self.namespace) + "/" + self.key


class LangGraphStoreConnector:
    """Strike, undo and write-back refusal for the items under one namespace prefix and one withsay `session`.

    `namespace` is a non-empty prefix and bounds what a strike can touch. `text_key` names the text in each value.
    `session` is the withsay session whose errata apply; `None` means every active erratum of the ledger root.
    `index` is passed as the fourth argument of every `put` the connector makes (`None` = the store's configured
    fields, `False` = not indexed, or a list of fields; with `False`, `InMemoryStore` keeps the item's earlier
    vectors, so a struck item is still found by a query matching the claim). `limit` bounds a scan; `strict` makes
    `put` raise instead of failing open; `on_incomplete="stop"` makes `put` raise `WithsayIncomplete` when the check
    of the text was cut or did not run in full (the default `"proceed"` writes as before, unless the daemon reports
    `profile: strict`, which makes `"stop"` the default; an explicit argument wins).

    For `withsay.unlearn`: `name` is the channel name (`store:<name>`; default `langgraph:<namespace joined by .>`)
    and `search` the caller's own retrieval (`query -> results`, each with `namespace`, `key` and `value`).

    `guard_scope` is the host's hold scope (unlearn.md §21.3), sent with every guarded write: declared by the host; not
    authenticated. Take it from trusted configuration, never from user input.
    """

    def __init__(
        self,
        store: Any,
        *,
        namespace: tuple[str, ...],
        text_key: str,
        session: str | None,
        client: Client | None = None,
        index: Any = None,
        limit: int = 10_000,
        strict: bool = False,
        on_incomplete: OnIncomplete | None = None,
        name: str | None = None,
        search: Callable[[str], Iterable[Any]] | None = None,
        compare_and_set: CompareAndSet | None = None,
        require_conditional: bool = False,
    guard_scope: str | None = None,
    ) -> None:
        if not namespace:
            raise ValueError("namespace must be a non-empty prefix")
        if limit < 1:
            raise ValueError("limit must be at least 1")
        check_on_incomplete(on_incomplete)
        self.on_incomplete: OnIncomplete | None = on_incomplete
        check_guard_scope(guard_scope)
        self.guard_scope = guard_scope
        self.store = store
        self.namespace = tuple(namespace)
        self.text_key = text_key
        self.session = session
        self.client = client or Client()
        self.index = index
        self.limit = limit
        self.strict = strict
        self._cas = compare_and_set
        self._refuse_writes = require_conditional and compare_and_set is None
        writers = "single-writer-assumed" if compare_and_set is None else "conditional"
        self.SUPPORT: Mapping[str, str] = {
            "discovery": "fixture-only",
            "conditional_mutation": "unsupported" if compare_and_set is None else "enforced",
            "recovery_fidelity": "fixture-only",
            "version_propagation": "fixture-only",
            "write_interception": "fixture-only",  # this connector's `put` only
            "retrieval_coverage": "unsupported",  # `reprobe` never sets `complete`
            "writers": "refused" if self._refuse_writes else writers,
        }
        self._path = text_key.split(".")
        self.channel = "store:" + (name or "langgraph:" + ".".join(self.namespace))[:100]
        self.can: tuple[str, ...] = ("placeholder", "delete")
        self.not_reached: tuple[str, ...] = (  # what `plan` prints beside this channel (unlearn.md §10.2)
            "a store a graph writes through directly",
            "the store's own history, backups and the earlier vectors of an index it did not re-embed",
        )
        self._search = search or self._native_search
        self._located: dict[str, _Item] = {}

    @classmethod
    def enforced(cls, store: Any, *, compare_and_set: CompareAndSet, **kwargs: Any) -> LangGraphStoreConnector:
        """The configuration for a store other writers use (frameworks.md §21.1): every write is conditional, and a
        write the daemon cannot check or recheck is refused (`strict`, `on_incomplete="stop"`). The other arguments
        are the constructor's. A writer that goes around `compare_and_set` is still not excluded."""
        if compare_and_set is None:
            raise ValueError("an enforced connector needs compare_and_set")
        return cls(store, compare_and_set=compare_and_set, require_conditional=True, strict=True,
                   on_incomplete="stop", **kwargs)  # fmt: skip

    def strike(self, *, apply: bool = False) -> Report:
        """Mark every item whose text repeats an active erratum. A dry run (`apply=False`) only reports.

        Never deletes. Raises on a daemon failure; an item whose write raises is reported as skipped, one changed
        since the scan as skipped `"changed"`.
        """
        items, scanned, complete = self._scan()
        changes: list[Change] = []
        for it in items:
            if intact(it.text, it.value):  # already struck; a struck item rewritten since is checked again
                continue
            found = ordered(self.client.reasserts_all(it.text, self.session))
            if not found:
                continue
            e = found[0]
            after = struck_text(it.text, found)
            skipped = self._put(it, after, struck_meta({}, it.text, found)) if apply else None
            changes.append(Change(it.id, e.erratum_id, e.receipt, it.text, after, apply and skipped is None, skipped))
        return self._noted(changes, scanned, complete)

    def undo(self, erratum_id: str | None = None) -> Report:
        """Take back one correction at a time. With `erratum_id`, that correction is withdrawn from the items struck
        under it; without, every correction that is no longer active. An item that still re-asserts a correction is
        rendered again with the rest and stays marked; otherwise its original text goes back byte-identical and the
        flag is set false; the rest of the value is kept. An item changed since the strike, or since the scan, is
        skipped as `"changed"`. Raises on a daemon failure."""
        items, scanned, complete = self._scan()
        active = {e.erratum_id for e in self.client.errata(None).items} if erratum_id is None else set()
        todo = [i for i in items if i.value.get(META_STRUCK) is True and undo_candidate(i.value, erratum_id, active)]
        one = one_per_item(self.client) if todo else None
        changes: list[Change] = []
        for it in todo:
            eid, receipt = str(it.value.get(META_ERRATUM)), str(it.value.get(META_RECEIPT) or "")
            u = decide_undo(self.client, self.session, it.text, it.value, erratum_id, active, single=one is not None)
            note = join_notes(u.note, one)
            if u.state == "changed":
                changes.append(Change(it.id, eid, receipt, it.text, it.text, False, "changed", note))
                continue
            skipped = self._put(it, u.text, u.flags)
            changes.append(Change(it.id, eid, receipt, it.text, u.text, skipped is None, skipped, note))
        return Report(tuple(changes), scanned, complete, **report_conflicts("undo", changes))

    def _noted(self, changes: list[Change], scanned: int, complete: bool) -> Report:
        """The report, with the daemon's one-correction limit on every line when it has it."""
        note = one_per_item(self.client) if changes else None
        noted = tuple(replace(c, note=join_notes(c.note, note)) for c in changes)
        return Report(noted, scanned, complete, **report_conflicts("strike", changes))

    def put(self, namespace: tuple[str, ...], key: str, value: Any, *args: Any, **kwargs: Any) -> None:
        """`store.put(namespace, key, value, *args, **kwargs)`, refused with `WithsayStruck` when the text at
        `text_key` re-asserts an erratum or repeats withheld content, or the value's `source_version` is a withheld
        tag. The connector's `namespace` and `index` do not apply here.

        A daemon failure logs one warning per process and writes anyway, unless `strict`. Under
        `on_incomplete="stop"` the value is checked again after the write; if a withholding became active in between,
        `WithsayIncomplete` names the item, which stays written. Under `"proceed"` that window is not seen.
        """
        text = self._text(value)
        texts = [text] if text is not None else []
        versions, malformed = versions_of(value)
        stop = stop_on_incomplete(self.client, self.on_incomplete)
        generation = refuse(
            self.client, texts, self.session, strict=self.strict, on_incomplete="stop" if stop else "proceed",
            versions=versions, malformed_version=malformed, scope=self.guard_scope,
        )  # fmt: skip
        self.store.put(namespace, key, value, *args, **kwargs)
        if stop and generation is not None:
            self._recheck(".".join(namespace) + "/" + key, texts, versions, generation)

    def _recheck(self, item: str, texts: list[str], versions: Sequence[str], generation: int) -> None:
        """Raise `WithsayIncomplete` if the active set moved during the write and now refuses it (§20.1)."""
        try:
            now = self.client.scan_detailed(
                texts, session=self.session, record=False, site="write_back", versions=versions, scope=self.guard_scope
            )
        except WithsayError as e:
            raise WithsayIncomplete(f"the write could not be rechecked; {item} was written and needs review") from e
        if now.generation != generation and (now.hits or now.version_hits or not now.complete):
            raise WithsayIncomplete(
                f"a withholding became active during this write; {item} was written and needs review"
            )

    # -- withsay.unlearn connector interface (design unlearn.md §10.2)

    def locate(self) -> Scan:
        """Read the scope again, as it is now. `complete` is false when `limit` cut the scan. `Item.metadata` is the
        whole value, which is what `restore` puts back. A string `source_version` key of the value is
        `Item.source_version`, the tag a plan finds an item by."""
        items, _, complete = self._scan()
        self._located = {_loc(it.namespace, it.key): replace(it, value=copy.deepcopy(it.value)) for it in items}
        return Scan(
            tuple(Item(k, it.text, version_of(it.value), copy.deepcopy(it.value)) for k, it in self._located.items()),
            complete,
        )

    def remove(self, action: Pending) -> Outcome:
        """Placeholder (`put`) or delete, only if `get` still returns the value `locate` read and, with
        `compare_and_set`, the item is still the revision it read; the outcome carries the text read back after the
        write."""
        if (refused := unsupported(self.can, action)) is not None:
            return refused
        if self._refuse_writes:
            return Outcome("skipped", why=_NO_CONDITIONAL)
        seen = self._located.get(action.locator)
        if seen is None:
            return Outcome("skipped", why="the item was not in the last locate")
        try:  # before the first write: an error here means nothing changed
            now = self.store.get(seen.namespace, seen.key)
            if now is None or now.value != seen.value:
                return Outcome("skipped", why="changed")
            held = held_by_another(self._text(now.value), action)
            if held and "restore_coverage" in self.client.capabilities():
                return Outcome("skipped", why=f"already withheld by {held}")  # §21.2: the first placeholder stays
            value = None
            if action.act != "delete":
                value = self._with_text(seen.value, str(action.placeholder))
                value[META_WITHHELD] = tag_of(action.placeholder)
        except Exception as e:
            return Outcome("failed", why=why(e))
        try:  # from the write on, the outcome may be unknown (unlearn.md §21.1)
            if not self._write(seen.namespace, seen.key, seen.raw, value):
                return Outcome("skipped", why=_CONFLICT)
            back = self.store.get(seen.namespace, seen.key)
        except Exception as e:
            return Outcome("unknown", why=why(e))
        if value is None and back is not None:
            if self._cas is not None:  # the conditional delete reported success: what is there now is another write
                return Outcome("applied", why=_RECREATED)
            return Outcome("unknown", why="the item is still there after delete")
        return Outcome("applied", readback=None if back is None else self._text(back.value))

    def restore(self, action: Pending, original: Original) -> Outcome:
        """Put the exact earlier value back, only if the item still holds the placeholder (a deleted item is
        `put` again under the same key). An item that already holds it (an earlier call wrote and was not reported)
        is `restored` without a write."""
        if self._refuse_writes:
            return Outcome("not_restored", why=_NO_CONDITIONAL)
        try:
            ns, key = _unloc(action.locator)
            now = self.store.get(ns, key)
            if action.act == "delete":
                value, kept = self._with_text(dict(original.metadata), original.text), None
                if now is not None:
                    if now.value != value:
                        return Outcome("not_restored", why="the key exists again")
                    return Outcome("restored", readback=original.text)
            else:
                if now is not None and META_WITHHELD not in now.value and self._text(now.value) == original.text:
                    return Outcome("restored", readback=original.text)
                tag = None if now is None else now.value.get(META_WITHHELD)
                if now is None or self._text(now.value) != placeholder_of(tag):
                    return Outcome("not_restored", why="changed since it was withheld" if now else "the item is absent")
                if action.placeholder not in (None, placeholder_of(tag)):
                    return Outcome("not_restored", why="changed since it was withheld")
                # `remove` changed only the text and the flag: any other difference is an edit made during the hold
                value, kept = restore_meta(self._with_text(now.value, original.text), original.metadata)
        except Exception as e:
            return Outcome("not_restored", why=why(e))
        try:
            if not self._write(ns, key, now, value):  # `now` is None for a deleted item: the key must be absent
                return Outcome("not_restored", why=_CONFLICT)
            back = self.store.get(ns, key)
        except Exception as e:
            return Outcome("unknown", why=why(e))
        return Outcome("restored", readback=None if back is None else self._text(back.value), why=kept)

    def read(self, action: Pending) -> Read:
        """What the store holds at the locator now, for `reconcile`."""
        now = self.store.get(*_unloc(action.locator))
        return Read(False) if now is None else Read(True, self._text(now.value))

    def reprobe(self, queries: Sequence[str]) -> Mapping[str, Any]:
        """A retrieval route from `search`; `complete` is never set (the connector cannot vouch for top-k)."""
        return retrieval_route(
            self.channel, self._search, queries, id=lambda r: _loc(tuple(r.namespace), str(r.key)),
            text=lambda r: self._text(r.value), version=lambda r: route_version(r.value),
        )  # fmt: skip

    def _native_search(self, query: str) -> Iterable[Any]:
        return list(self.store.search(self.namespace, query=query, limit=PAGE_SIZE))

    def _scan(self) -> tuple[list[_Item], int, bool]:
        """Every item with text among up to `limit` items under the prefix, the item count, and whether that was
        all of them. All pages are read before any write: a store may order by update time, and a write would
        shift the pages."""
        raw: list[Any] = []
        while True:
            n = min(PAGE_SIZE, self.limit - len(raw))
            page = list(self.store.search(self.namespace, limit=n, offset=len(raw)))[:n]
            raw += page
            if len(page) < n:
                complete = True
                break
            if len(raw) >= self.limit:
                complete = False
                break
        items = []
        for item in raw:
            text = self._text(item.value)
            if text is not None:
                items.append(_Item(tuple(item.namespace), str(item.key), item.value, text, item))
        return items, len(raw), complete

    def _text(self, value: Any) -> str | None:
        """The non-empty `str` at `text_key`, else None."""
        for k in self._path:
            if not isinstance(value, Mapping):
                return None
            value = value.get(k)
        return value if isinstance(value, str) and value else None

    def _with_text(self, value: dict[str, Any], text: str) -> dict[str, Any]:
        """A deep copy of `value` with `text` at `text_key`."""
        out = copy.deepcopy(value)
        node = out
        for k in self._path[:-1]:
            node = node[k]
        node[self._path[-1]] = text
        return out

    def _put(self, it: _Item, text: str, flags: dict[str, Any]) -> str | None:
        """Write a copy of the value with `text` at `text_key` and `flags` at the top level, with the connector's
        `index` and never `ttl`, only if `store.get` still returns the value scanned and the conditional write, when
        there is one, applies (else `"changed"`); the error message (≤ 200 chars) if building, reading or writing
        raises."""
        if self._refuse_writes:
            return _NO_CONDITIONAL
        try:
            value = {**self._with_text(it.value, text), **flags}
            now = self.store.get(it.namespace, it.key)
            if now is None or now.value != it.value:
                return "changed"
            if not self._write(it.namespace, it.key, it.raw, value):
                return "changed"
        except Exception as e:
            return (str(e) or type(e).__name__)[:200]
        return None

    def _write(self, namespace: tuple[str, ...], key: str, expected: Any, value: dict[str, Any] | None) -> bool:
        """Put `value`, or delete for None, through `compare_and_set` when there is one; False: not applied."""
        if self._cas is not None:
            return self._cas(namespace, key, expected, value, self.index)
        if value is None:
            self.store.delete(namespace, key)
        else:
            self.store.put(namespace, key, value, self.index)
        return True


__all__ = [
    "META_ERRATUM",
    "META_ORIGINAL",
    "META_RECEIPT",
    "META_STRUCK",
    "META_WITHHELD",
    "TESTED_WITH",
    "Change",
    "LangGraphStoreConnector",
    "Report",
    "WithsayStruck",
]
