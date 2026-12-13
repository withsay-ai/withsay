"""Withholding: the client side of the `unlearn_*` ops.

Withsay changes no model. A withholding replaces a subject with a placeholder in the channels the caller shows it,
checks text for the subject, signs what it did and keeps what it replaced in a local vault so it can be put back.
Nothing here calls a store's package, and no daemon error is swallowed (R17): a `WithsayError` reaches the caller.
A result has no success flag and no truth value on purpose: read `status` and the three lists.

Standard library only; no store's package is imported. A connector's methods may be coroutines when used through the
async twins. The ops are `unlearn_plan`, `unlearn_apply`, `unlearn_report`, `unlearn_verify`, `unlearn_restore`,
`unlearn_show`, `unlearn_scan` and `unlearn_reconcile` (docs/design/unlearn.md sections 5 and 21), and
`delivery_report`, with which a host says what it did with a guard reply (docs/design/delivery-report.md).
"""

from __future__ import annotations

import inspect
import uuid
from collections import Counter
from collections.abc import Callable, Generator, Mapping, Sequence
from dataclasses import dataclass, field
from typing import Any, Protocol, TypeVar, cast

from ._proto import Hit, WithsayError, parse
from .client import AsyncClient, Client
from .revocation import Control, _source

__all__ = [
    "HEADER",
    "NOT_REACHED",
    "Applied",
    "Connector",
    "DeliveryReport",
    "Hit",
    "Item",
    "Manifest",
    "Original",
    "Outcome",
    "Pending",
    "Plan",
    "Read",
    "Reconciled",
    "Restored",
    "Result",
    "Scan",
    "Subject",
    "aapply",
    "adelivery_report",
    "aplan",
    "apply",
    "areconcile",
    "arestore",
    "ascan",
    "ashow",
    "averify",
    "delivery_report",
    "plan",
    "reconcile",
    "restore",
    "scan",
    "show",
    "verify",
    "withhold_spans",
]

# Printed once per result. The same strings are in the Rust and TypeScript sides.
HEADER = "Withsay changes no model. A withholding acts on the channels listed below and on nothing else."

# Printed and signed with every result, in this order.
NOT_REACHED: tuple[str, ...] = (
    "trained or fine-tuned model weights",
    "provider-side logs, retention and abuse-monitoring copies",
    "provider and harness prompt caches",
    "context already sent to a model in a running session",
    "answers already delivered",
    "paraphrased, summarised or translated derivatives without a tag or a declared link",
    "embeddings outside the registered channels",
    "stores, files and namespaces not given to the plan",
    "backups, snapshots, replicas and git history",
    "logs, traces and exports written before the withholding",
    "other machines, clones and tenants",
    "anything a person remembers or copied by hand",
)


@dataclass(frozen=True)
class Subject:
    """What the caller withholds: its `text` (the daemon hashes it) or only its `sha256`, and 1 to 16 explicit
    `markers` of 12 to 512 folded characters. No marker is derived from a document automatically.

    `guard_scope` (1 to 128 bytes) limits the hold to writers that declare that scope, and writers that declare none
    (§21.3). It is a scope declared by the host; not authenticated. Without it, or against a daemon without
    `hold_scope`, the hold is root-wide. It is not `scope`, which says where the subject lives."""

    id: str
    text: str | None = None
    sha256: str | None = None
    markers: Sequence[str] = ()
    tags: Sequence[str] = ()
    scope: str = "local"
    purpose: str | None = None
    derived: Sequence[str] = ()
    guard_scope: str | None = None


# --- the connector interface: the seam between this module and each store's connector file ---------------------


@dataclass(frozen=True)
class Item:
    """One item of a store scope as `locate` read it."""

    id: str
    text: str
    source_version: str | None = None
    metadata: Mapping[str, Any] = field(default_factory=dict)


@dataclass(frozen=True)
class Scan:
    """What `locate` read. `complete` is true only when no limit or page cut the scope."""

    items: tuple[Item, ...]
    complete: bool


@dataclass(frozen=True)
class Original:
    """What `restore` puts back: the exact text, metadata and (where the connector can read it) vector."""

    text: str
    metadata: Mapping[str, Any] = field(default_factory=dict)
    vector: str | None = None


@dataclass(frozen=True)
class Pending:
    """One action the daemon leaves to the caller. `pre_hs` (apply) and `post_hs` (restore) are salted hashes the
    connector does not compute: it compares the item with the text `locate` returned, writes, reads back."""

    n: int
    channel: str
    locator: str
    act: str  # "placeholder" or "delete"
    placeholder: str | None = None
    pre_hs: str | None = None
    post_hs: str | None = None
    original: Original | None = None


@dataclass(frozen=True)
class Outcome:
    """What a connector did. `state`: `applied`, `skipped`, `failed`, `restored`, `restored_new_id`, `not_restored` or
    `unknown` (the write may or may not have landed, §21.1; only `reconcile` settles it).
    `readback` is the item's text as the connector read it after its write; `new_id` is set by a store that
    assigned a new id on re-insert."""

    state: str
    readback: str | None = None
    why: str | None = None
    new_id: str | None = None


@dataclass(frozen=True)
class Read:
    """What a connector sees now at one locator. `text` is None for an item with no text."""

    present: bool
    text: str | None = None


class Connector(Protocol):
    """A store the caller can act on. A connector's methods may be coroutines when used through the async twins.

    Optional: `read(action: Pending) -> Read | None`, which `reconcile` uses to say what the store holds after a write
    of unknown outcome. None or an exception means not available, and the action stays unknown.

    An exception out of `remove` or `restore` is `unknown`, so raise only when the write may have happened; return
    `failed` (`restore`: `not_restored`) when it certainly did not.
    """

    channel: str  # "store:<name>", unique per call
    can: tuple[str, ...]  # ("placeholder",) or ("placeholder", "delete")

    def locate(self) -> Scan:
        """Read the scope again, as it is now."""
        ...

    def remove(self, action: Pending) -> Outcome:
        """Compare-and-set: act only if the item's text still equals what `locate` returned for this id."""
        ...

    def restore(self, action: Pending, original: Original) -> Outcome:
        """Put `original` back, only if the item still equals the placeholder."""
        ...

    def reprobe(self, queries: Sequence[str]) -> Mapping[str, Any]:
        """A retrieval route (frameworks.md §19.2) built from the caller's own search."""
        ...


# --- results: no success flag and no truth value ---


@dataclass(frozen=True)
class Plan:
    """A dry run. Changes no channel. `acted` lists what apply would act on, `looked_at` what was found and not
    acted on, `not_reached` what was found and cannot be reached, `never` is `NOT_REACHED`."""

    status: str
    draft: str
    plan_sha256: str
    occurrences: tuple[Mapping[str, Any], ...]
    sessions: tuple[str, ...]
    acted: tuple[Mapping[str, Any], ...]
    looked_at: tuple[Mapping[str, Any], ...]
    not_reached: tuple[Mapping[str, Any], ...]
    never: tuple[str, ...]
    raw: Mapping[str, Any]

    @property
    def binds_digest(self) -> bool:
        """True when the daemon said it applies only the plan whose digest it is given."""
        return self.raw.get("binds_digest") is True


@dataclass(frozen=True)
class Applied:
    """The result of `apply`. `status`: `applied`, `partly_applied`, `restored`, `partly_restored` or `released`.

    `mode` is `bound` when the apply carried the plan's digest and `local` when it did not (a draft id, or
    `bound=False`): a local apply acts on whatever the draft holds now. `plan_sha256` is the digest of the plan the
    daemon applied. `replayed` is true when the daemon had already completed this `operation_id` and did nothing again.
    `approval_declared` is the `approval` the caller sent, as the daemon recorded it: a declaration by the caller, not
    authenticated and not an authorisation.
    """

    status: str
    id: str
    recovery: str  # "vault", "vault_encrypted" or "none"
    acted: tuple[Mapping[str, Any], ...]
    looked_at: tuple[Mapping[str, Any], ...]
    not_reached: tuple[Mapping[str, Any], ...]
    never: tuple[str, ...]
    raw: Mapping[str, Any]
    mode: str = "local"
    plan_sha256: str | None = None
    replayed: bool = False
    approval_declared: Mapping[str, Any] | None = None
    unresolved: tuple[int, ...] = ()  # actions of unknown outcome: `reconcile` them
    conflicts: Mapping[str, int] = field(default_factory=dict)  # {"remove": n}: items another writer changed first
    replan: str | None = None  # what to do about `conflicts`


@dataclass(frozen=True)
class DeliveryReport:
    """The result of `delivery_report`: a receipt that records what the host said it did with a guard reply.

    `recorded_as` is the label the ledger holds it under (declared by the host; not observed by Withsay.ai).
    `replayed` is true when the same sighting and outcome had been reported already and nothing was signed again.
    """

    receipt: str
    index: int
    reply: str
    outcome: str
    replayed: bool
    recorded_as: str
    raw: Mapping[str, Any]


@dataclass(frozen=True)
class Result:
    """The result of `verify`: the `revocation_check` result for the routes given, plus the sightings since the
    declaration. `status`: `found`, `not_observed`, `incomplete` or `needs_attention`."""

    status: str
    id: str
    statement: str
    sightings: int
    routes: tuple[Mapping[str, Any], ...]
    unobserved: tuple[str, ...]
    acted: tuple[Mapping[str, Any], ...]
    looked_at: tuple[Mapping[str, Any], ...]
    not_reached: tuple[Mapping[str, Any], ...]
    never: tuple[str, ...]
    reasons: tuple[str, ...]  # why a `needs_attention` or `incomplete` status is not calm; empty when there is none
    raw: Mapping[str, Any]


@dataclass(frozen=True)
class Restored:
    """The result of `restore`; the same lists as `Applied`.

    `still_withheld`: actions left as placeholders because another active hold covers them, each with `by`; no
    connector is asked to put them back. `now_eligible`: actions of other holds that this restore or release
    uncovered (`id`, `n`). `needs_attention`: what the daemon says to plan again.
    """

    status: str
    id: str
    recovery: str
    acted: tuple[Mapping[str, Any], ...]
    looked_at: tuple[Mapping[str, Any], ...]
    not_reached: tuple[Mapping[str, Any], ...]
    never: tuple[str, ...]
    raw: Mapping[str, Any]
    unresolved: tuple[int, ...] = ()
    still_withheld: tuple[Mapping[str, Any], ...] = ()
    now_eligible: tuple[Mapping[str, Any], ...] = ()
    needs_attention: tuple[str, ...] = ()
    conflicts: Mapping[str, int] = field(default_factory=dict)  # {"restore": n}
    replan: str | None = None


@dataclass(frozen=True)
class Reconciled:
    """The result of `reconcile`. `acted` and `looked_at` cover the actions of this call only."""

    status: str
    id: str
    acted: tuple[Mapping[str, Any], ...]
    looked_at: tuple[Mapping[str, Any], ...]
    raw: Mapping[str, Any]
    unresolved: tuple[int, ...] = ()
    replayed: bool = False  # the same results had settled these before; nothing was signed
    conflicts: Mapping[str, int] = field(default_factory=dict)
    replan: str | None = None


@dataclass(frozen=True)
class Manifest:
    """One withholding as `show` reads it: no withheld content."""

    id: str
    label: str
    state: str
    recovery: str
    salt_present: bool
    sightings: int
    last_verify: str | None
    actions: tuple[Mapping[str, Any], ...]
    not_reached: tuple[Mapping[str, Any], ...]
    never: tuple[str, ...]
    raw: Mapping[str, Any]


# --- orchestration: one flow per function, driven by a blocking or an asyncio client --------------------------------
#
# A flow is a generator that yields the daemon requests and connector calls it needs and returns its result. The two
# drivers differ only in how they run those effects, so each function and its async twin share one body.

T = TypeVar("T")

# Limits of docs/design/unlearn.md section 5: a request holds at most 8 channels, 2,000 items per channel and 4 MiB of
# text; a larger scope is planned in several calls with `extend`.
_MAX_CHANNELS = 8
_MAX_ITEMS = 2000
_MAX_BYTES = 4 * 1024 * 1024

_ACTS = ("placeholder", "delete")
_NOT_ACTED = frozenset(
    {"skipped", "failed", "pending", "not_restored", "intent", "unknown", "still_withheld", "would_stay_withheld"}
)


@dataclass(frozen=True)
class _Send:
    op: str
    params: dict[str, Any]


@dataclass(frozen=True)
class _Call:
    fn: Callable[..., Any]
    args: tuple[Any, ...]


@dataclass(frozen=True)
class _Caps:
    """The daemon's `health.capabilities`, read once per connection."""


_Eff = _Send | _Call | _Caps
_Flow = Generator[_Eff, Any, T]


def _call_now(c: _Call) -> Any:
    out = c.fn(*c.args)
    if inspect.isawaitable(out):
        if inspect.iscoroutine(out):
            out.close()
        raise TypeError("a connector method is a coroutine function: use the async twin (aplan, aapply, ...)")
    return out


async def _acall(c: _Call) -> Any:
    out = c.fn(*c.args)
    return await out if inspect.isawaitable(out) else out


def _drive(client: Client, flow: _Flow[T]) -> T:
    try:
        eff = next(flow)
        while True:
            val: Any
            try:
                if isinstance(eff, _Caps):
                    val = client.capabilities()
                else:
                    val = client.request(eff.op, eff.params) if isinstance(eff, _Send) else _call_now(eff)
            except Exception as e:
                eff = flow.throw(e)
            else:
                eff = flow.send(val)
    except StopIteration as done:
        return cast(T, done.value)


async def _adrive(client: AsyncClient, flow: _Flow[T]) -> T:
    try:
        eff = next(flow)
        while True:
            val: Any
            try:
                if isinstance(eff, _Caps):
                    val = await client.capabilities()
                else:
                    val = await client.request(eff.op, eff.params) if isinstance(eff, _Send) else await _acall(eff)
            except Exception as e:
                eff = flow.throw(e)
            else:
                eff = flow.send(val)
    except StopIteration as done:
        return cast(T, done.value)


# --- helpers ---


def _lst(raw: Mapping[str, Any], key: str) -> tuple[Mapping[str, Any], ...]:
    return tuple(raw.get(key) or ())


def _never(raw: Mapping[str, Any]) -> tuple[str, ...]:
    n = raw.get("never")
    return tuple(n) if isinstance(n, list) else NOT_REACHED


def _by_channel(connectors: Sequence[Connector]) -> dict[str, Connector]:
    out: dict[str, Connector] = {}
    for c in connectors:
        if not c.channel.startswith("store:"):
            raise ValueError(f"connector channel {c.channel!r} must start with 'store:'")
        if c.channel in out:
            raise ValueError(f"two connectors for channel {c.channel!r}")
        out[c.channel] = c
    return out


def _channel(c: Connector, scan_: Scan, support: bool) -> dict[str, Any]:
    items = [{"id": i.id, "text": i.text, "source_version": i.source_version} for i in scan_.items]
    out: dict[str, Any] = {
        "kind": "store", "name": c.channel.removeprefix("store:"), "items": items, "complete": scan_.complete,
        "mode": getattr(c, "mode", "placeholder"), "can": list(c.can),
    }  # fmt: skip
    # Hints a connector may carry: what it cannot reach, and the vector column it can read and write (None: it names
    # none, which the daemon lists as not reached). A connector without the attribute says nothing.
    if hints := getattr(c, "not_reached", ()):
        out["not_reached"] = list(hints)
    if hasattr(c, "vector_column"):
        out["vector_column"] = getattr(c, "vector_column", None)
    if support and (declared := getattr(c, "SUPPORT", None)):  # what the connector says it can do (§21.1)
        out["support"] = dict(declared)
    return out


def _pages(channels: Sequence[dict[str, Any]]) -> list[list[dict[str, Any]]]:
    """Split channels into requests within the wire limits. A channel cut across requests keeps its name."""
    pages: list[list[dict[str, Any]]] = [[]]
    used = 0
    for ch in channels:
        items, i = ch["items"], 0
        while True:
            if len(pages[-1]) >= _MAX_CHANNELS:
                pages.append([])
                used = 0
            j = i
            while j < len(items) and j - i < _MAX_ITEMS:
                size = len(items[j]["text"].encode())
                if used and used + size > _MAX_BYTES:
                    break
                used, j = used + size, j + 1
            if j > i or not items:
                pages[-1].append({**ch, "items": items[i:j]})
            i = j
            if i >= len(items):
                break
            pages.append([])
            used = 0
    return pages


def _plan_params(
    subject: Subject,
    channels: list[dict[str, Any]],
    paths: Sequence[str],
    also: Sequence[int],
    scope_file: str,
    recovery: bool | None,
    session: str | None,
    extend: str | None,
    scoped: bool = False,
) -> dict[str, Any]:
    s: dict[str, Any] = {"id": subject.id}
    if subject.text is not None:
        s["text"] = subject.text
    if subject.sha256 is not None:
        s["sha256"] = subject.sha256
    if scoped and subject.guard_scope is not None:
        s["guard_scope"] = subject.guard_scope
    # An extension adds channels to a draft that already holds the paths and links of the first call.
    s |= {
        "markers": list(subject.markers), "tags": list(subject.tags), "scope": subject.scope,
        "purpose": subject.purpose, "derived": [] if extend else list(subject.derived),
    }  # fmt: skip
    return {
        "subject": s, "channels": channels, "paths": [] if extend else list(paths),
        "also": [] if extend else list(also),
        "scope_file": scope_file, "recovery": None if recovery is None else ("vault" if recovery else "none"),
        "extend": extend, "context": ({"session": session} if session is not None else {}) | {"harness": "sdk"},
    }  # fmt: skip


def _plan(raw: dict[str, Any]) -> Plan:
    occ = tuple(raw["occurrences"])
    return Plan(
        status=str(raw["status"]), draft=str(raw["draft"]), plan_sha256=str(raw["plan_sha256"]), occurrences=occ,
        sessions=tuple(raw.get("sessions") or ()), acted=tuple(o for o in occ if o.get("act") in _ACTS),
        looked_at=tuple(o for o in occ if o.get("act") not in _ACTS), not_reached=_lst(raw, "not_reached"),
        never=_never(raw), raw=raw,
    )  # fmt: skip


def _split(raw: Mapping[str, Any], why: str) -> tuple[tuple[Mapping[str, Any], ...], tuple[Mapping[str, Any], ...]]:
    """(acted, looked at): what the daemon or a connector acted on, and what it left as it was (`why` for pending)."""
    waiting = {e.get("n") for e in raw.get("pending") or ()}
    actions = tuple(a for a in _lst(raw, "actions") if a.get("n") not in waiting)  # listed once, as pending
    left = tuple(
        {"n": e.get("n"), "channel": e.get("channel"), "locator": e.get("locator"), "state": "pending", "why": why}
        for e in raw.get("pending") or ()
    )
    acted = tuple(a for a in actions if a.get("state") not in _NOT_ACTED)
    return acted, tuple(a for a in actions if a.get("state") in _NOT_ACTED) + left


def _applied(raw: dict[str, Any], why: str, mode: str, tally: Mapping[str, int]) -> Applied:
    acted, looked = _split(raw, why)
    return Applied(
        status=str(raw["status"]), id=str(raw["id"]), recovery=str(raw.get("recovery") or ""), acted=acted,
        looked_at=looked, not_reached=_lst(raw, "not_reached"), never=_never(raw), raw=raw,
        mode=str(raw.get("mode") or mode), plan_sha256=raw.get("plan_sha256"), replayed=raw.get("replayed") is True,
        approval_declared=raw.get("approval_declared"), unresolved=_unresolved(raw), **conflict_fields(tally),
    )  # fmt: skip


def _restored(raw: dict[str, Any], why: str, tally: Mapping[str, int]) -> Restored:
    acted, looked = _split(raw, why)
    report = raw.get("report") or {}  # the reply to `unlearn_report`, kept by `_settle`
    return Restored(
        status=str(raw["status"]), id=str(raw["id"]), recovery=str(raw.get("recovery") or ""), acted=acted,
        looked_at=looked, not_reached=_lst(raw, "not_reached"), never=_never(raw), raw=raw,
        unresolved=_unresolved(raw), still_withheld=tuple(a for a in looked if a.get("state") == "still_withheld"),
        now_eligible=_lst(raw, "now_eligible") + _lst(report, "now_eligible"),
        needs_attention=tuple(str(r) for r in (*_lst(raw, "reasons"), *_lst(report, "reasons"))),
        **conflict_fields(tally),
    )  # fmt: skip


def _reconciled(raw: dict[str, Any], tally: Mapping[str, int]) -> Reconciled:
    acted, looked = _split(raw, "no connector was given for this channel")
    return Reconciled(
        status=str(raw["status"]), id=str(raw["id"]), acted=acted, looked_at=looked, raw=raw,
        unresolved=_unresolved(raw), replayed=raw.get("replayed") is True, **conflict_fields(tally),
    )  # fmt: skip


def is_conflict(why: str | None) -> bool:
    """A write that lost to another writer (frameworks.md §21.1): `conflict: …` or `changed …`."""
    return (why or "").startswith(("conflict:", "changed"))


def conflict_fields(conflicts: Mapping[str, int]) -> dict[str, Any]:
    """The `conflicts` and `replan` of a result, from `{verb: count}` with no zero counts."""
    n = sum(conflicts.values())
    replan = f"{n} item(s) changed since they were read; plan again" if n else None
    return {"conflicts": dict(conflicts), "replan": replan}


def _unresolved(raw: Mapping[str, Any]) -> tuple[int, ...]:
    return tuple(raw.get("unresolved") or ())


def _pending(e: Mapping[str, Any], phase: str) -> Pending:
    o = e["original"] if phase == "restore" else None
    original = Original(str(o["text"]), dict(o.get("metadata") or {}), o.get("vector")) if o is not None else None
    return Pending(
        n=int(e["n"]), channel=str(e["channel"]), locator=str(e["locator"]), act=str(e.get("act") or "placeholder"),
        placeholder=e.get("placeholder"), pre_hs=e.get("pre_hs"), post_hs=e.get("post_hs"), original=original,
    )  # fmt: skip


def _act(c: Connector, p: Pending, phase: str) -> _Flow[Outcome]:
    """One connector call. An exception from the connector is an outcome, not a raise; a daemon error is neither.
    The exception is `unknown`: the call may have reached the store (§21.1)."""
    try:
        if phase == "apply":
            return cast(Outcome, (yield _Call(c.remove, (p,))))
        assert p.original is not None
        return cast(Outcome, (yield _Call(c.restore, (p, p.original))))
    except WithsayError:
        raise
    except Exception as e:
        return Outcome("unknown", why=(str(e) or type(e).__name__)[:200])


def _settle(
    raw: dict[str, Any], phase: str, by: Mapping[str, Connector], tally: Counter[str]
) -> _Flow[dict[str, Any]]:
    """Run the pending actions through their connectors, report them in one `unlearn_report`, fold the report in.

    A pending action with no connector is left unreported: nothing was tried, and the result lists it.
    """
    wid = parse(lambda r: str(r["id"]), raw)
    results: list[dict[str, Any]] = []
    left: list[Any] = []
    for e in raw.get("pending") or ():
        c = by.get(str(e.get("channel")))
        if c is None:
            left.append(e)
            continue
        p = parse(lambda d: _pending(d, phase), e)
        out = yield from _act(c, p, phase)
        if is_conflict(out.why):
            tally["remove" if phase == "apply" else "restore"] += 1
        state = "not_restored" if phase == "restore" and out.state == "failed" else out.state
        if state == "unknown" and "unlearn_reconcile" not in (yield _Caps()):  # an older daemon takes no `unknown`
            state = "failed" if phase == "apply" else "not_restored"
        res: dict[str, Any] = {"n": p.n, "state": state, "readback": out.readback, "why": out.why}
        if out.new_id is not None:
            res["new_id"] = out.new_id
        results.append(res)
    if not results:
        return dict(raw)
    rep = yield _Send("unlearn_report", {"id": wid, "phase": phase, "results": results})
    merged = {a["n"]: a for a in raw.get("actions") or ()} | {a["n"]: a for a in rep.get("actions") or ()}
    return {**raw, "status": rep.get("status", raw.get("status")), "actions": list(merged.values()),
            "pending": left, "unresolved": rep.get("unresolved") or [], "report": rep}  # fmt: skip


def _reconcile(
    wid: str,
    by: Mapping[str, Connector],
    tally: Counter[str],
    declare: Mapping[int, str] | None = None,
    declared_by: Mapping[str, str] | None = None,
) -> _Flow[dict[str, Any]]:
    """Read what the store holds for each unknown action, let the daemon classify it (§21.1), and dispatch only what it
    sends back. A connector is located before it is read, so an edit made after the read is refused by `remove`."""
    shown = yield _Send("unlearn_show", {"id": wid})
    todo = [a for a in shown.get("actions") or () if a.get("state") == "unknown" and str(a.get("channel")) in by]
    for ch in dict.fromkeys(str(a["channel"]) for a in todo):
        yield _Call(by[ch].locate, ())
    results: list[dict[str, Any]] = []
    for a in todo:
        read = getattr(by[str(a["channel"])], "read", None)
        if read is None:
            continue
        p = parse(lambda d: Pending(int(d["n"]), str(d["channel"]), str(d["locator"]), str(d["act"]),
                                    placeholder=f"[withheld {wid} #{d['n']}]"), a)  # fmt: skip
        try:
            got: Read | None = yield _Call(read, (p,))
        except WithsayError:
            raise
        except Exception:
            got = None
        present = got is not None and got.present
        results.append({"n": p.n, "available": got is not None, "present": present,
                        "readback": got.text if got is not None and present else None})  # fmt: skip
    params: dict[str, Any] = {"id": wid, "results": results}
    if declare:
        params["declare"] = {str(n): word for n, word in declare.items()}
    if declared_by is not None:
        params["declared_by"] = dict(declared_by)
    raw: dict[str, Any] = yield _Send("unlearn_reconcile", params)
    for a in raw.get("actions") or ():  # what the daemon itself found changed
        verb = {"skipped": "remove", "not_restored": "restore"}.get(str(a.get("state")))
        if verb is not None and a.get("decision") == "settled":
            tally[verb] += 1
    sent = raw.get("pending") or ()
    left: list[Any] = []
    for phase in ("apply", "restore"):  # a restore entry carries its original
        again = [e for e in sent if ("original" in e) == (phase == "restore")]
        if not again:
            continue
        raw = yield from _settle({**raw, "pending": again}, phase, by, tally)
        left += raw.get("pending") or ()
    # The pending entries carry withheld text; the result a caller keeps does not.
    return {**raw, "pending": [{k: v for k, v in e.items() if k != "original"} for e in left]}


def _resend(raw: dict[str, Any], by: Mapping[str, Connector], tally: Counter[str]) -> _Flow[dict[str, Any]]:
    """A replay or resume of `apply`. The first call may have written before it stopped, so each pending action is
    reported `unknown` and reconciled: the daemon, which alone can tell the original from an edit, says what to send
    again. A daemon without `unlearn_reconcile` cannot, so nothing is dispatched (today's behaviour)."""
    mine = [e for e in raw.get("pending") or () if str(e.get("channel")) in by]
    if not mine or "unlearn_reconcile" not in (yield _Caps()):
        return dict(raw)
    wid = parse(lambda r: str(r["id"]), raw)
    why = "the apply stopped before this action was reported"
    rep = yield _Send("unlearn_report", {"id": wid, "phase": "apply", "results": [
        {"n": e["n"], "state": "unknown", "readback": None, "why": why} for e in mine
    ]})  # fmt: skip
    done = yield from _reconcile(wid, by, tally)
    actions: dict[Any, Any] = {}
    for reply in (raw, rep, done):
        actions |= {a["n"]: a for a in reply.get("actions") or ()}
    left = [e for e in raw.get("pending") or () if str(e.get("channel")) not in by]
    return {**raw, "status": done.get("status", raw.get("status")), "actions": list(actions.values()),
            "pending": left + list(done.get("pending") or ()), "unresolved": done.get("unresolved") or []}  # fmt: skip


# --- flows ---


def _plan_flow(
    subject: Subject,
    connectors: Sequence[Connector],
    paths: Sequence[str],
    also: Sequence[int],
    scope_file: str,
    recovery: bool | None,
    session: str | None,
) -> _Flow[Plan]:
    channels = []
    by = _by_channel(connectors)
    declares = any(getattr(c, "SUPPORT", None) for c in by.values())
    caps = (yield _Caps()) if declares or subject.guard_scope is not None else frozenset()
    support, scoped = declares and "channel_support" in caps, "hold_scope" in caps
    for c in by.values():
        channels.append(_channel(c, (yield _Call(c.locate, ())), support))
    raw: dict[str, Any] = {}
    draft: str | None = None
    for page in _pages(channels):
        raw = yield _Send(
            "unlearn_plan", _plan_params(subject, page, paths, also, scope_file, recovery, session, draft, scoped)
        )
        draft = parse(lambda r: str(r["draft"]), raw)
    return parse(_plan, raw)


_UNBOUND = "this daemon does not bind an apply to a plan digest"
_APPROVAL = ("approver", "policy_version", "expires_at")  # what every daemon takes; the rest needs `approval_binding`


def _apply_flow(
    plan_: Plan | str,
    connectors: Sequence[Connector],
    operation_id: str | None,
    bound: bool,
    approval: Mapping[str, str] | None = None,
    resume: bool = False,
) -> _Flow[Applied]:
    by = _by_channel(connectors)
    digest = None
    if bound and isinstance(plan_, Plan):
        # An older daemon ignores the digest and applies, so this is checked before anything is sent.
        if not plan_.binds_digest:
            raise WithsayError("unsupported", _UNBOUND)
        digest = plan_.plan_sha256
    if approval is not None and set(approval) - set(_APPROVAL) and "approval_binding" not in (yield _Caps()):
        # Sending it without them would apply under an approval that binds less than the caller gave.
        raise WithsayError("unsupported", "this daemon cannot bind an approval")
    draft = plan_ if isinstance(plan_, str) else plan_.draft
    # A Plan names the caller's items; a bare draft id does not, and every located item goes to the daemon to compare.
    want = None if isinstance(plan_, str) else {(o["channel"], o["locator"]) for o in plan_.occurrences}
    items: list[dict[str, Any]] = []
    for ch, c in by.items():
        if want is not None and not any(ch == w[0] for w in want):
            continue
        for i in (yield _Call(c.locate, ())).items:
            if want is None or (ch, i.id) in want:
                items.append({"channel": ch, "id": i.id, "text": i.text, "metadata": dict(i.metadata), "vector": None})
    params: dict[str, Any] = {"draft": draft, "resume": resume, "items": items}
    if digest is not None:
        params["expected_plan_sha256"] = digest
        operation_id = operation_id or (None if resume else f"op-{uuid.uuid4().hex}")
    if operation_id is not None:
        params["operation_id"] = operation_id
    if approval is not None:
        params["approval"] = dict(approval)
    raw = yield _Send("unlearn_apply", params)
    if digest is not None and raw.get("plan_sha256") != digest:  # the daemon did not confirm the plan it applied
        raise WithsayError("unsupported", _UNBOUND)
    again = resume or raw.get("replayed") is True
    tally: Counter[str] = Counter()
    settled = yield from (_resend(raw, by, tally) if again else _settle(raw, "apply", by, tally))
    mode = "local" if digest is None else "bound"
    return parse(lambda r: _applied(r, "no connector was given for this channel", mode, tally), settled)


def _verify_flow(
    id: str,
    connectors: Sequence[Connector],
    queries: Sequence[str],
    routes: Sequence[Mapping[str, Any]],
    control: Control | None,
    unobserved: Sequence[str],
    markers: Sequence[str] | None,
) -> _Flow[Result]:
    sent = [dict(r) for r in routes]  # a route is sent as given: `complete` is the caller's vouch, never ours
    given = {str(r.get("name")) for r in sent}
    skipped = [u for u in unobserved if u not in given]  # the daemon refuses a name that is tested and unobserved
    for c in _by_channel(connectors).values():
        if c.channel in given:
            continue  # the caller's own route for this channel stands: the connector is not asked, nothing is listed
        route = None
        if queries:
            try:
                route = yield _Call(c.reprobe, (tuple(queries),))
            except WithsayError:
                raise
            except Exception:
                route = None  # not probed: listed in `unobserved`, below
        if route:  # an empty route is a connector saying it cannot probe
            sent.append(dict(route))
        elif c.channel not in skipped:
            skipped.append(c.channel)
    ctl = None if control is None else {"source": _source(control.source), "markers": list(control.markers)}
    raw = yield _Send("unlearn_verify", {
        "id": id, "routes": sent, "control": ctl, "unobserved": skipped,
        "markers": None if markers is None else list(markers),
    })  # fmt: skip
    return parse(_result, raw)


def _result(raw: dict[str, Any]) -> Result:
    un = tuple(raw.get("unobserved") or ())
    routes = _lst(raw, "routes")
    return Result(
        status=str(raw["status"]), id=str(raw["id"]), statement=str(raw["statement"]),
        sightings=int(raw.get("sightings") or 0), routes=routes, unobserved=un, acted=(), looked_at=routes,
        not_reached=_lst(raw, "not_reached") or tuple({"channel": u, "reason": "not tested on this call"} for u in un),
        never=_never(raw), reasons=tuple(str(r) for r in raw.get("reasons") or ()), raw=raw,
    )  # fmt: skip


def _restore_flow(
    id: str,
    connectors: Sequence[Connector],
    channels: Sequence[str] | None,
    dry_run: bool,
    release_only: bool,
) -> _Flow[Restored]:
    by = _by_channel(connectors)
    params = {"id": id, "channels": None if channels is None else list(channels), "dry_run": dry_run,
              "release_only": release_only}  # fmt: skip
    raw = yield _Send("unlearn_restore", params)
    tally: Counter[str] = Counter()
    if dry_run or release_only:  # nothing is put back, so no connector is called
        settled, why = dict(raw), "a dry run or a release changes no channel"
    else:
        settled, why = (yield from _settle(raw, "restore", by, tally)), "no connector was given for this channel"
    # The pending entries carry withheld text; the result a caller keeps does not.
    settled["pending"] = [{k: v for k, v in e.items() if k != "original"} for e in settled.get("pending") or ()]
    return parse(lambda r: _restored(r, why, tally), settled)


def _reconcile_flow(
    id: str,
    connectors: Sequence[Connector],
    declare: Mapping[int, str] | None,
    declared_by: Mapping[str, str] | None,
) -> _Flow[Reconciled]:
    by = _by_channel(connectors)
    if "unlearn_reconcile" not in (yield _Caps()):
        raise WithsayError("unsupported", "this daemon cannot reconcile an unknown outcome")
    tally: Counter[str] = Counter()
    raw = yield from _reconcile(id, by, tally, declare, declared_by)
    return parse(lambda r: _reconciled(r, tally), raw)


def _delivery(raw: dict[str, Any]) -> DeliveryReport:
    return DeliveryReport(
        receipt=str(raw["receipt"]), index=int(raw["index"]), reply=str(raw["reply"]), outcome=str(raw["outcome"]),
        replayed=raw.get("replayed") is True, recorded_as=str(raw["recorded_as"]), raw=raw,
    )  # fmt: skip


def _delivery_flow(
    withholding: str, sighting: str, outcome: str, reporter: Mapping[str, str | None] | None, note: str | None
) -> _Flow[DeliveryReport]:
    params: dict[str, Any] = {"withholding": withholding, "sighting": sighting, "outcome": outcome}
    if reporter is not None:
        params["reporter"] = dict(reporter)
    if note is not None:
        params["note"] = note
    return parse(_delivery, (yield _Send("delivery_report", params)))


def _manifest(d: dict[str, Any]) -> Manifest:
    return Manifest(
        id=str(d["id"]), label=str(d["label"]), state=str(d["state"]), recovery=str(d["recovery"]),
        salt_present=bool(d["salt_present"]), sightings=int(d["sightings"]), last_verify=d.get("last_verify"),
        actions=_lst(d, "actions"), not_reached=_lst(d, "not_reached"), never=_never(d), raw=d,
    )  # fmt: skip


def _show_flow(id: str | None) -> _Flow[Manifest | tuple[Manifest, ...]]:
    raw = yield _Send("unlearn_show", {"id": id})
    if id is not None:
        return parse(_manifest, raw)
    # The list holds summaries (a count of actions, no salt state); each withholding is read in full.
    out = []
    for wid in parse(lambda r: [str(w["id"]) for w in r["withholdings"]], raw):
        out.append(parse(_manifest, (yield _Send("unlearn_show", {"id": wid}))))
    return tuple(out)


# --- functions ---


def plan(
    client: Client,
    subject: Subject,
    connectors: Sequence[Connector] = (),
    *,
    paths: Sequence[str] = (),
    also: Sequence[int] = (),
    scope_file: str = "span",
    recovery: bool | None = None,  # None: the daemon's default
    session: str | None = None,
) -> Plan:
    """Pages a large scope with `extend`. Changes no channel."""
    return _drive(client, _plan_flow(subject, connectors, paths, also, scope_file, recovery, session))


def apply(
    client: Client,
    plan: Plan | str,
    connectors: Sequence[Connector] = (),
    *,
    operation_id: str | None = None,
    bound: bool = True,
    approval: Mapping[str, str] | None = None,
    resume: bool = False,
) -> Applied:
    """`plan` is a `Plan` or a draft id.

    Given a `Plan`, the request carries its `plan_sha256` and an `operation_id` (generated when none is given), so
    the daemon refuses a draft that changed since the plan was read and does nothing twice for a retried id. Reuse
    the same `operation_id` to retry. Given a draft id, or with `bound=False`, there is no digest: local mode.
    Raises `WithsayError("unsupported")` before sending anything when a bound apply is asked of a daemon whose plan
    reply did not say `binds_digest`.

    `resume=True` finishes the withholding this draft already became. It, and a retry of an `operation_id`, settle the
    actions still pending: each is first read back (`reconcile`), so one already written is not written again and one
    edited since is left alone. Run one call per `operation_id` at a time: nothing locks a replay against a first call
    that is still dispatching.

    `approval` is `{"approver": ..., "policy_version": ..., "expires_at": <RFC 3339 time with an offset>}`. It is a
    declaration by the caller: the daemon does not authenticate it, records it as declared by the caller, and refuses
    an `expires_at` in the past (`invalid_state`, nothing applied). It is not an authorisation.

    It may also name `plan_sha256`, `scope` (the subject's `scope`), `action_class` (`"reversible"` or
    `"irreversible"`) and `reviewer` (§21.4). A daemon with `approval_binding` refuses one that does not fit the plan
    or the host's approval policy (`invalid_state`, nothing applied); for a daemon without it, nothing is sent and
    `apply` raises `unsupported`. These are declared by the caller too; not authenticated.
    """
    return _drive(client, _apply_flow(plan, connectors, operation_id, bound, approval, resume))


def reconcile(
    client: Client,
    id: str,
    connectors: Sequence[Connector] = (),
    *,
    declare: Mapping[int, str] | None = None,
    declared_by: Mapping[str, str] | None = None,
) -> Reconciled:
    """Settle the actions of unknown outcome (§21.1): each connector's `read` says what the store holds, the daemon
    decides, and only what it sends back is dispatched. `declare` (`{n: "applied" | "not_applied" | "restored" |
    "not_restored"}`) with `declared_by` (`{"operator", "note"}`) settles one no read-back can. An action that was
    never reported is not `unknown`: retry `apply` or `resume` it. `WithsayError("unsupported")` on a daemon without
    `unlearn_reconcile`.
    """
    return _drive(client, _reconcile_flow(id, connectors, declare, declared_by))


def verify(
    client: Client,
    id: str,
    connectors: Sequence[Connector] = (),
    *,
    queries: Sequence[str] = (),
    routes: Sequence[Mapping[str, Any]] = (),
    control: Control | None = None,
    unobserved: Sequence[str] = (),
    markers: Sequence[str] | None = None,
) -> Result:
    """Never sets `complete` on a route (R8)."""
    return _drive(client, _verify_flow(id, connectors, queries, routes, control, unobserved, markers))


def restore(
    client: Client,
    id: str,
    connectors: Sequence[Connector] = (),
    *,
    channels: Sequence[str] | None = None,
    dry_run: bool = False,
    release_only: bool = False,
) -> Restored:
    return _drive(client, _restore_flow(id, connectors, channels, dry_run, release_only))


def show(client: Client, id: str | None = None) -> Manifest | tuple[Manifest, ...]:
    """`None`: every withholding."""
    return _drive(client, _show_flow(id))


def delivery_report(
    client: Client,
    withholding: str,
    sighting: str,
    outcome: str,
    *,
    reporter: Mapping[str, str | None] | None = None,
    note: str | None = None,
) -> DeliveryReport:
    """Say what the host did with the reply to a sighting. This is the host's word.

    `sighting` is the receipt hash (`sha256:...`) of a `found_in_output` receipt of `withholding`. `outcome` is
    `acted_on`, `not_acted_on` or `not_known`. `reporter` (`harness`, `agent`) and `note` (200 characters at most)
    are declarations too: the daemon cannot tell who the host is. The ledger holds the statement as declared by the
    host and not observed by Withsay.ai; it does not change the withholding's status. The same sighting and outcome
    again is `replayed`; another outcome is signed again. A daemon that predates the op answers `unknown_op`.
    """
    return _drive(client, _delivery_flow(withholding, sighting, outcome, reporter, note))


def scan(
    client: Client, texts: Sequence[str], *, session: str | None = None, record: bool = True, site: str | None = None
) -> tuple[Hit, ...]:
    return client.scan(texts, session=session, record=record, site=site)


def withhold_spans(text: str, hits: Sequence[Hit], index: int) -> str:
    """Put the placeholder into the byte ranges of `hits` that belong to `texts[index]`.

    Overlapping ranges become one span, named by the first hit. A hit with no range is ignored; a range outside the
    text or inside a character raises `ValueError`.
    """
    raw = text.encode()
    spans: list[tuple[int, int, str]] = []
    for h in sorted((h for h in hits if h.text == index and h.range is not None), key=lambda h: h.range or (0, 0)):
        start, end = h.range or (0, 0)
        if not 0 <= start <= end <= len(raw):
            raise ValueError(f"range {start}..{end} is outside a text of {len(raw)} bytes")
        if spans and start < spans[-1][1]:
            spans[-1] = (spans[-1][0], max(end, spans[-1][1]), spans[-1][2])
        else:
            spans.append((start, end, h.id))
    out, at = [], 0
    for start, end, wid in spans:
        out += [raw[at:start].decode(), f"[withheld {wid}]"]
        at = end
    return "".join(out) + raw[at:].decode()


# --- async twins (an `AsyncClient`; a connector's methods may be coroutines) ------------------------------------


async def aplan(
    client: AsyncClient,
    subject: Subject,
    connectors: Sequence[Connector] = (),
    *,
    paths: Sequence[str] = (),
    also: Sequence[int] = (),
    scope_file: str = "span",
    recovery: bool | None = None,
    session: str | None = None,
) -> Plan:
    return await _adrive(client, _plan_flow(subject, connectors, paths, also, scope_file, recovery, session))


async def aapply(
    client: AsyncClient,
    plan: Plan | str,
    connectors: Sequence[Connector] = (),
    *,
    operation_id: str | None = None,
    bound: bool = True,
    approval: Mapping[str, str] | None = None,
    resume: bool = False,
) -> Applied:
    return await _adrive(client, _apply_flow(plan, connectors, operation_id, bound, approval, resume))


async def areconcile(
    client: AsyncClient,
    id: str,
    connectors: Sequence[Connector] = (),
    *,
    declare: Mapping[int, str] | None = None,
    declared_by: Mapping[str, str] | None = None,
) -> Reconciled:
    return await _adrive(client, _reconcile_flow(id, connectors, declare, declared_by))


async def averify(
    client: AsyncClient,
    id: str,
    connectors: Sequence[Connector] = (),
    *,
    queries: Sequence[str] = (),
    routes: Sequence[Mapping[str, Any]] = (),
    control: Control | None = None,
    unobserved: Sequence[str] = (),
    markers: Sequence[str] | None = None,
) -> Result:
    return await _adrive(client, _verify_flow(id, connectors, queries, routes, control, unobserved, markers))


async def arestore(
    client: AsyncClient,
    id: str,
    connectors: Sequence[Connector] = (),
    *,
    channels: Sequence[str] | None = None,
    dry_run: bool = False,
    release_only: bool = False,
) -> Restored:
    return await _adrive(client, _restore_flow(id, connectors, channels, dry_run, release_only))


async def ashow(client: AsyncClient, id: str | None = None) -> Manifest | tuple[Manifest, ...]:
    return await _adrive(client, _show_flow(id))


async def adelivery_report(
    client: AsyncClient,
    withholding: str,
    sighting: str,
    outcome: str,
    *,
    reporter: Mapping[str, str | None] | None = None,
    note: str | None = None,
) -> DeliveryReport:
    return await _adrive(client, _delivery_flow(withholding, sighting, outcome, reporter, note))


async def ascan(
    client: AsyncClient,
    texts: Sequence[str],
    *,
    session: str | None = None,
    record: bool = True,
    site: str | None = None,
) -> tuple[Hit, ...]:
    return await client.scan(texts, session=session, record=record, site=site)
