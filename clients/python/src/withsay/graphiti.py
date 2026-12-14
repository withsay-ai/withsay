"""Graphiti connector (frameworks.md §15.4): strike facts that repeat an active erratum, undo, refuse write-back.

Duck-typed and async: written for `graphiti_core.Graphiti` 0.32.1 as read in its source (Neo4j and FalkorDB save
paths; tested against fakes only) and never imports `graphiti_core`. A fact (`EntityEdge.fact`) matches when the
daemon's `reasserts` finds an active erratum in its text. The text is rewritten in place on the same edge; nothing
is deleted or invalidated.

Each write is `edge.generate_embedding(graphiti.embedder)` then `edge.save(graphiti.driver)`: the namespace's
`graphiti.edges.entity.save` drops `reference_time`, and a bare `edge.save` on a listed edge stores a null embedding.

Limits:
1. Episodes and entity / community summaries are not struck: an episode has no persisted slot to keep the original
   in. `retrieve_episodes` and episode search still return the claim.
2. `add_episode` lets an LLM rewrite the text into facts, so a stored fact is often a paraphrase that `reasserts`
   does not match. The strike catches facts that kept the claim's wording, such as those given to `add_triplet`.
3. Every struck or restored edge costs one call to the caller's embedder (withsay itself calls no model). The
   embedding is recomputed on undo, equal to the old one only if the embedder is deterministic.
4. A later `add_episode` may resolve against a struck edge and rewrite it or drop its attributes: re-run `strike`.
   An edge whose flags were dropped is no longer seen by `undo`.
5. `graphiti.edges.entity.save` and `graphiti.add_*` called directly are not guarded; only the connector's are.
6. Temporal fields (`valid_at`, `invalid_at`, `expired_at`, `reference_time`) are left as read: a struck fact is not
   expired, so search keeps returning it with the marker. Filter on the `withsay_struck` attribute to hide it.
7. A strike is not a ledger receipt and `policy.strike` is not consulted (`apply=True` is the caller's consent);
   errata with hashed excerpts never match; struck facts stay retrievable. A fact restating several errata is struck
   under all of them (`withsay_corrections`), and `undo` takes back one correction at a time, re-rendering the fact
   with the rest while any still applies. A daemon that does not send every correction (`reasserts_all`) strikes
   under one, and the report line says so. Graphiti stores only primitive attribute values, so the list
   `withsay_corrections` is stored as a JSON string and decoded on read (`Item.metadata` carries the list).
8. A write waits when its check was cut or did not run in full only with `on_incomplete="stop"`
   (`WithsayIncomplete`); the default `"proceed"` writes as before, unless the daemon reports `profile: strict`, which
   makes `"stop"` the default; an explicit argument wins. `strict` keeps its meaning.
9. Not atomic. Just before each save the edge is read again (`graphiti.edges.entity.get_by_uuids`) and skipped as
   `"changed"` if any field the save writes back differs from the scan; a write landing between that read and the
   save (`SET e = $edge_data` replaces the whole map) is still lost.

Withholding (`withsay.unlearn`; the four methods are coroutines, for the async twins): `locate`, `remove`, `restore`
and `reprobe` make the connector a channel `store:graphiti:<group_ids>`. `remove` rewrites the edge's `fact` in
place to the daemon's placeholder with the attribute `withsay_withheld`, re-embeds it with the caller's embedder and
saves by F38's route; only `placeholder` is offered (`can`), a delete is refused as `skipped`. `restore` writes back
the original `fact` with the edge's current attributes minus `withsay_withheld` (the whole attribute map travels as
`Item.metadata`), so an attribute a person edited during the hold is kept and the outcome names it, and re-embeds the
original.
Not reached: episodes and entity or community summaries that state the fact, other edges that restate it, and the
database's own history; the edge stays valid and retrievable (as the placeholder). `reprobe` runs `search=` (default
`graphiti.search(query, group_ids=...)`) and never sets `complete`; a row's `source_version` attribute travels with it
as its version tag.
"""

from __future__ import annotations

import inspect
import json
from collections.abc import Callable, Iterable, Mapping, Sequence
from dataclasses import replace
from typing import Any

from ._proto import Hit, WithsayError, WithsayIncomplete
from ._strike import (
    META_CORRECTIONS,
    META_ERRATUM,
    META_ORIGINAL,
    META_RECEIPT,
    META_STRUCK,
    META_WITHHELD,
    NO_PRECONDITION,
    NO_SCOPES,
    ONE_NOTE,
    Change,
    OnIncomplete,
    Report,
    Undo,
    WithsayStruck,
    astop_on_incomplete,
    check_guard_scope,
    check_on_incomplete,
    correction_ids,
    held_by_another,
    intact,
    join_notes,
    judge,
    legacy_id,
    note_no_generation,
    ordered,
    placeholder_of,
    report_conflicts,
    restore_meta,
    restored_meta,
    route_version,
    struck_meta,
    struck_text,
    tag_of,
    undo_candidate,
    unsupported,
    version_of,
    why,
)
from .client import AsyncClient, fail_open
from .revocation import retrieval_route
from .unlearn import Item, Original, Outcome, Pending, Read, Scan

TESTED_WITH = "fakes of graphiti-core 0.32.1 (read from source)"
PAGE_SIZE = 100  # get_by_group_ids page size
WATCHED = ("fact", "episodes", "valid_at", "invalid_at", "expired_at", "reference_time", "name")  # + attributes


class GraphitiConnector:
    """Strike, undo and write-back refusal for the facts of some Graphiti `group_ids` and one withsay `session`.

    `group_ids` (required, non-empty) bounds what a strike can touch. `session` is the withsay session whose errata
    apply; `None` means every active erratum of the ledger root. `limit` bounds a scan; `strict` makes the guarded
    `add_*` methods raise on a daemon failure instead of failing open; `on_incomplete="stop"` makes them raise
    `WithsayIncomplete` when the check of the text was cut or did not run in full.

    For `withsay.unlearn`: `name` is the channel name (`store:<name>`; default `graphiti:<group_ids joined by ,>`)
    and `search` the caller's own retrieval (`query -> edges`, sync or async, each with `uuid` and `fact`).

    `single_writer=True` assumes that nothing else writes these items between the connector's read and its write: the
    store offers no atomic precondition. With False, `strike`, `undo` and `remove` are `skipped` and `restore`
    `not_restored`, and `SUPPORT["writers"]` is `"refused"`; `add` is unchanged (frameworks.md §21.1).

    `guard_scope` is the host's hold scope (unlearn.md §21.3), sent with every guarded write: declared by the host; not
    authenticated. Take it from trusted configuration, never from user input.
    """

    def __init__(
        self,
        graphiti: Any,
        *,
        group_ids: list[str],
        session: str | None,
        client: AsyncClient | None = None,
        limit: int = 10_000,
        strict: bool = False,
        on_incomplete: OnIncomplete | None = None,
        name: str | None = None,
        search: Callable[[str], Any] | None = None,
        single_writer: bool = True,
    guard_scope: str | None = None,
    ) -> None:
        if not group_ids:
            raise ValueError("group_ids must name at least one group")
        if limit < 1:
            raise ValueError("limit must be at least 1")
        check_on_incomplete(on_incomplete)
        self.on_incomplete: OnIncomplete | None = on_incomplete
        check_guard_scope(guard_scope)
        self.guard_scope = guard_scope
        self.graphiti = graphiti
        self.group_ids = list(group_ids)
        self.session = session
        self.client = client or AsyncClient()
        self.limit = limit
        self.strict = strict
        self.channel = "store:" + (name or "graphiti:" + ",".join(self.group_ids))[:100]
        self.single_writer = single_writer
        self.SUPPORT: Mapping[str, str] = {"writers": "single-writer-assumed" if single_writer else "refused"}
        self.can: tuple[str, ...] = ("placeholder",)
        self.not_reached: tuple[str, ...] = (  # what `plan` prints beside this channel (unlearn.md §10.2)
            "episodes and entity summaries that state the fact",
            "the edge stays valid and retrievable (as the placeholder)",
        )
        self._search = search or self._native_search
        self._located: dict[str, str] = {}  # uuid -> the fact `locate` read

    async def strike(self, *, apply: bool = False) -> Report:
        """Mark every fact that repeats an active erratum. A dry run (`apply=False`) only reports.

        Never deletes or expires an edge. Raises on a daemon failure; an edge whose write raises is reported skipped.
        """
        edges, scanned, complete = await self._scan()
        changes: list[Change] = []
        for edge in edges:
            text, meta = edge.fact, _attrs(edge)
            if intact(text, meta):  # already struck; a struck fact rewritten since is checked again
                continue
            found = ordered(await self.client.reasserts_all(text, self.session))
            if not found:
                continue
            e = found[0]
            after = struck_text(text, found)
            skipped = None if self.single_writer else NO_PRECONDITION  # a dry run names the refusal too
            if apply:
                skipped = await self._try_write(edge, after, struck_meta(meta, text, found))
            changes.append(Change(str(edge.uuid), e.erratum_id, e.receipt, text, after, apply and skipped is None,
                                  skipped))  # fmt: skip
        note = await self._one() if changes else None
        noted = tuple(replace(c, note=note) for c in changes)
        return Report(noted, scanned, complete, **report_conflicts("strike", changes))

    async def undo(self, erratum_id: str | None = None) -> Report:
        """Take back one correction at a time. With `erratum_id`, that correction is withdrawn from the facts struck
        under it; without, every correction that is no longer active. A fact that still re-asserts a correction is
        rendered again with the rest and stays marked; otherwise its original text goes back byte-identical and the
        flag is set false. A fact changed since the strike is skipped as `"changed"`. Raises on a daemon failure.
        """
        edges, scanned, complete = await self._scan()
        active = {e.erratum_id for e in (await self.client.errata(None)).items} if erratum_id is None else set()
        todo = [(ed, m) for ed in edges if (m := _attrs(ed)).get(META_STRUCK) is True]
        todo = [(ed, m) for ed, m in todo if undo_candidate(m, erratum_id, active)]
        one = await self._one() if todo else None
        changes: list[Change] = []
        for edge, meta in todo:
            text, eid, receipt = edge.fact, str(meta.get(META_ERRATUM)), str(meta.get(META_RECEIPT) or "")
            u = await self._decide(text, meta, erratum_id, active, single=one is not None)
            note = join_notes(u.note, one)
            if u.state == "changed":
                changes.append(Change(str(edge.uuid), eid, receipt, text, text, False, "changed", note))
                continue
            skipped = await self._try_write(edge, u.text, {**meta, **u.flags})
            changes.append(Change(str(edge.uuid), eid, receipt, text, u.text, skipped is None, skipped, note))
        return Report(tuple(changes), scanned, complete, **report_conflicts("undo", changes))

    async def _decide(
        self, text: str, meta: Mapping[str, Any], erratum_id: str | None, active: set[str], *, single: bool
    ) -> Undo:
        """`_strike.decide_undo` over `AsyncClient` (that one takes the sync client)."""
        eid = legacy_id(text, meta)
        ok, note = judge(text, meta, await self.client.errata_named([eid]) if eid else ())
        original = meta.get(META_ORIGINAL)
        if not isinstance(original, str) or not ok:
            return Undo("changed", text, {}, note)
        drop = {erratum_id} if erratum_id is not None else {i for i in correction_ids(meta) if i not in active}
        left = (
            []
            if single
            else [e for e in await self.client.reasserts_all(original, self.session) if e.erratum_id not in drop]
        )
        if left:
            return Undo("re-rendered", struck_text(original, left), struck_meta({}, original, left), note)
        return Undo("restored", original, restored_meta({}), note)

    async def _one(self) -> str | None:
        """`ONE_NOTE` for a daemon that does not send every correction a text re-asserts."""
        try:
            caps = (await self.client.health()).get("capabilities") or ()
        except WithsayError:
            return None
        return None if "reasserts_all" in caps else ONE_NOTE

    async def add_episode(self, *args: Any, **kwargs: Any) -> Any:
        """`graphiti.add_episode(...)`, refused with `WithsayStruck` when `episode_body` re-asserts an erratum."""
        body = kwargs["episode_body"] if "episode_body" in kwargs else args[1] if len(args) > 1 else None
        await self._refuse([body])
        return await self.graphiti.add_episode(*args, **kwargs)

    async def add_episode_bulk(self, bulk_episodes: Any, **kwargs: Any) -> Any:
        """`graphiti.add_episode_bulk(...)`, refused when any episode's `content` re-asserts an erratum."""
        await self._refuse([getattr(ep, "content", None) for ep in bulk_episodes])
        return await self.graphiti.add_episode_bulk(bulk_episodes, **kwargs)

    async def add_triplet(self, source_node: Any, edge: Any, target_node: Any, **kwargs: Any) -> Any:
        """`graphiti.add_triplet(...)`, refused when `edge.fact` re-asserts an erratum."""
        await self._refuse([getattr(edge, "fact", None)])
        return await self.graphiti.add_triplet(source_node, edge, target_node, **kwargs)

    # -- withsay.unlearn connector interface (design unlearn.md §10.2)

    async def locate(self) -> Scan:
        """Read the scope again, as it is now. `complete` is false when `limit` cut the scan. `Item.metadata` is the
        edge's attribute map, which is what `restore` writes back. A string `source_version` attribute is
        `Item.source_version`, the tag a plan finds an edge by."""
        edges, _, complete = await self._scan()
        self._located = {str(e.uuid): e.fact for e in edges}
        return Scan(
            tuple(Item(str(e.uuid), e.fact, version_of(_attrs(e)), _attrs(e)) for e in edges),
            complete,
        )

    async def remove(self, action: Pending) -> Outcome:
        """Rewrite the fact to the placeholder, only if the edge still has the fact `locate` read; the outcome carries
        the fact read back after the save. `delete` is not offered."""
        if (refused := unsupported(self.can, action)) is not None:
            return refused
        if not self.single_writer:
            return Outcome("skipped", why=NO_PRECONDITION)
        fact = self._located.get(action.locator)
        if fact is None:
            return Outcome("skipped", why="the edge was not in the last locate")
        try:  # before the save: an error here means nothing changed
            edge = await self._edge(action.locator)
        except Exception as e:
            return Outcome("failed", why=why(e))
        if edge is None or edge.fact != fact:
            return Outcome("skipped", why="changed")
        if (other := held_by_another(edge.fact, action)) and "restore_coverage" in await self.client.capabilities():
            return Outcome("skipped", why=f"already withheld by {other}")  # §21.2: the first placeholder stays
        try:  # `_write` raises from the save on: the outcome may be unknown (unlearn.md §21.1)
            meta = {**_attrs(edge), META_WITHHELD: tag_of(action.placeholder)}
            reason = await self._write(edge, str(action.placeholder), meta)
            if reason is not None:
                return Outcome("skipped" if reason == "changed" else "failed", why=reason)
            back = await self._edge(action.locator)
        except Exception as e:
            return Outcome("unknown", why=why(e))
        return Outcome("applied", readback=back.fact if back else None)

    async def restore(self, action: Pending, original: Original) -> Outcome:
        """Write the original fact back with the edge's current attributes minus `withsay_withheld`, and re-embed,
        only if the edge still holds the placeholder. `remove` changed only the fact and that attribute, so any other
        difference from `original.metadata` is an edit made during the hold: it is kept and the outcome names it.
        An edge that already holds the original (an earlier call saved and was not reported) is `restored` as is."""
        if not self.single_writer:
            return Outcome("not_restored", why=NO_PRECONDITION)
        if action.act != "placeholder":
            return Outcome("not_restored", why=f"this store does not offer {action.act}")
        try:
            edge = await self._edge(action.locator)
            if edge is None:
                return Outcome("not_restored", why="the edge is absent")
            tag = _attrs(edge).get(META_WITHHELD)
            if edge.fact == original.text and tag is None:
                return Outcome("restored", readback=edge.fact)
            if edge.fact != placeholder_of(tag) or action.placeholder not in (None, edge.fact):
                return Outcome("not_restored", why="changed since it was withheld")
            meta, kept = restore_meta(_attrs(edge), original.metadata)
        except Exception as e:
            return Outcome("not_restored", why=why(e))
        try:
            reason = await self._write(edge, original.text, meta)
            if reason is not None:
                return Outcome("not_restored", why=reason)
            back = await self._edge(action.locator)
        except Exception as e:
            return Outcome("unknown", why=why(e))
        return Outcome("restored", readback=back.fact if back else None, why=kept)

    async def read(self, action: Pending) -> Read:
        """What the graph holds under the locator's uuid now, for `areconcile`."""
        edge = await self._edge(action.locator)
        return Read(False) if edge is None else Read(True, edge.fact)

    async def reprobe(self, queries: Sequence[str]) -> Mapping[str, Any]:
        """A retrieval route from `search`; `complete` is never set (the connector cannot vouch for top-k)."""
        found: dict[str, list[Any]] = {}
        for q in queries:
            res = self._search(q)
            found[q] = list(await res if inspect.isawaitable(res) else res)
        return retrieval_route(
            self.channel, lambda q: found[q], queries, id=lambda e: str(e.uuid), text=lambda e: e.fact,
            version=lambda e: route_version(e.attributes),
        )  # fmt: skip

    def _native_search(self, query: str) -> Any:
        return self.graphiti.search(query, group_ids=self.group_ids)

    async def _edge(self, uuid: str) -> Any | None:
        """The edge as stored now, if it is in one of the groups."""
        now = list(await self.graphiti.edges.entity.get_by_uuids([uuid]))
        return now[0] if len(now) == 1 and now[0].group_id in self.group_ids else None

    async def _scan(self) -> tuple[list[Any], int, bool]:
        """Every edge with text among up to `limit` edges of the groups, the edge count, and whether that was all.

        All pages are read before the caller writes anything (§15.2)."""
        seen: list[Any] = []
        cursor: str | None = None
        while True:
            n = min(PAGE_SIZE, self.limit - len(seen))
            page = list(await self.graphiti.edges.entity.get_by_group_ids(self.group_ids, limit=n, uuid_cursor=cursor))
            seen += page[:n]
            if len(page) < n:
                complete = True
                break
            if len(seen) >= self.limit:
                complete = False
                break
            cursor = page[n - 1].uuid
        return [edge for edge in seen if isinstance(edge.fact, str) and edge.fact], len(seen), complete

    async def _write(self, edge: Any, text: str, meta: dict[str, Any]) -> str | None:
        """F38's route, nothing else assigned; `"changed"` when the edge moved since the scan; the error message
        (≤ 200 chars) when something before the save raises. An error from the save itself is raised: it may have
        landed."""
        try:
            read = _fields(edge)
            edge.fact = text
            edge.attributes = {k: json.dumps(v) if k == META_CORRECTIONS and isinstance(v, list) else v
                               for k, v in meta.items()}  # fmt: skip
            await edge.generate_embedding(self.graphiti.embedder)
            # Re-read after the embedder call: the save replaces the whole map and would revert a concurrent change.
            now = list(await self.graphiti.edges.entity.get_by_uuids([edge.uuid]))
            if len(now) != 1 or _fields(now[0]) != read:
                return "changed"
        except Exception as e:
            return why(e)
        await edge.save(self.graphiti.driver)
        return None

    async def _try_write(self, edge: Any, text: str, meta: dict[str, Any]) -> str | None:
        """`_write` for `strike` and `undo`, which report a failed save as `skipped`."""
        if not self.single_writer:
            return NO_PRECONDITION
        try:
            return await self._write(edge, text, meta)
        except Exception as e:
            return why(e)

    async def _refuse(self, texts: Iterable[Any]) -> None:
        """`_strike.refuse` over `AsyncClient`: an erratum first, then withheld content; a non-`str` text is skipped.
        Under `on_incomplete="stop"` a check that did not run in full and found nothing raises `WithsayIncomplete`."""
        stop = await astop_on_incomplete(self.client, self.on_incomplete)
        hit = None
        hits: tuple[Hit, ...] = ()
        unresolved: list[str] = []
        strs = [t for t in texts if isinstance(t, str)]
        try:
            for text in strs:
                if (hit := await self.client.reasserts(text, self.session)) is not None:
                    break
            if hit is None and strs:
                scope = self.guard_scope
                if scope is not None and "hold_scope" not in await self.client.capabilities():
                    unresolved.append(NO_SCOPES)  # sent unscoped: every hold matches, which is stricter
                    scope = None
                try:
                    scan = await self.client.scan_detailed(
                        strs, session=self.session, site="write_back", scope=scope
                    )
                except WithsayError as e:
                    if e.code != "unknown_op":  # an older daemon has no withholdings to check
                        raise
                    unresolved.append("the daemon cannot scan for withheld content")
                else:
                    hits = tuple(scan.hits)
                    if scan.generation is None:
                        note_no_generation(stop, unresolved)
                    unresolved += ["guard scan was cut"] * scan.truncated + [
                        f"guard warning: {w}" for w in scan.warnings
                    ]
        except WithsayError as e:
            if stop:
                raise WithsayIncomplete(f"check did not run: {why(e)}") from e
            fail_open(e, strict=self.strict)
        if hit is not None:
            raise WithsayStruck(hit)
        if hits:
            raise WithsayStruck(withheld_id=hits[0].id)
        if stop and unresolved:
            raise WithsayIncomplete("; ".join(unresolved))


def _attrs(edge: Any) -> dict[str, Any]:
    """The edge's attributes with `withsay_corrections` decoded from the JSON string it is stored as (Graphiti
    stores primitive values only); a value that does not decode to a list stays as it is."""
    attrs = dict(edge.attributes or {})
    v = attrs.get(META_CORRECTIONS)
    if isinstance(v, str):
        try:
            if isinstance(decoded := json.loads(v), list):
                attrs[META_CORRECTIONS] = decoded
        except ValueError:
            pass
    return attrs


def _fields(edge: Any) -> tuple[Any, ...]:
    """What a save writes back as read: the watched fields and the attributes."""
    return (*(getattr(edge, k) for k in WATCHED), dict(edge.attributes or {}))


__all__ = [
    "META_ERRATUM",
    "META_ORIGINAL",
    "META_RECEIPT",
    "META_STRUCK",
    "META_WITHHELD",
    "TESTED_WITH",
    "Change",
    "GraphitiConnector",
    "Report",
    "WithsayStruck",
]
