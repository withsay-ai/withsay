"""Shared strike core of the memory connectors (frameworks.md §15.2): marker text, flags, write-back refusal.

Imports only the client core and the stdlib-only `unlearn` types. Every connector strikes, undoes and refuses with
these, so the marker is the same byte for byte in every store and in both clients
(`spec/conformance/strike/marker.json`).
"""

from __future__ import annotations

import asyncio
import contextlib
import dataclasses
import hashlib
import inspect
import logging
import re
from collections.abc import Collection, Iterable, Mapping, Sequence
from dataclasses import dataclass, field
from typing import Any, Literal

from ._proto import Errata, Erratum, Hit, WithsayError, WithsayIncomplete, WitnessResult
from .client import Client, fail_open
from .unlearn import Outcome, Pending, conflict_fields, is_conflict, withhold_spans

META_STRUCK, META_ERRATUM, META_RECEIPT, META_ORIGINAL = (
    "withsay_struck",
    "withsay_erratum",
    "withsay_receipt",
    "withsay_original",
)
META_DIGEST = "withsay_digest"  # "sha256:<hex>" of the entire rendered text a strike wrote
META_CORRECTIONS = "withsay_corrections"  # [{"erratum_id", "receipt"}] in id order; META_ERRATUM holds the first
OnIncomplete = Literal["proceed", "stop"]
LEGACY_NOTE = "correction line not checked: this daemon cannot return a withdrawn correction"
ONE_NOTE = "this daemon returns one correction per item"
# `unlearn_scan` takes at most 64 versions of 1 to 4096 bytes; anything else fails the whole request, text check and all
MAX_VERSIONS, MAX_VERSION_BYTES = 64, 4096


META_VERSION = "source_version"  # a store's own version tag: `Item.source_version` when it is a string
META_WITHHELD = "withsay_withheld"  # "W-0042#3": the withholding and the action that wrote the placeholder
NO_SCOPES = "the daemon cannot scope holds"
NO_GENERATION = "the daemon reports no hold generation; the write cannot be rechecked"
NO_PRECONDITION = "this store offers no atomic precondition; use a controlled writer"
META_VECTOR = "withsay_vector"  # pgvector only: the saved vector travels in `Item.metadata`, which has no vector field
_PLACEHOLDER = re.compile(r"\[withheld (W-\d{4,}) #(\d+)\]")


class WithsayStruck(WithsayError):
    """Raised by a connector's guarded write when the text re-asserts an active erratum or repeats withheld content;
    nothing was written. `withheld_id` (`W-0042`) is set for the second case, and `erratum` then raises
    `AttributeError`: there is none."""

    def __init__(self, erratum: Erratum | None = None, *, withheld_id: str | None = None) -> None:
        if (erratum is None) == (withheld_id is None):
            raise ValueError("pass an erratum or a withheld_id")
        super().__init__("struck", erratum.text if erratum else f"the text repeats content withheld as {withheld_id}")
        self._erratum = erratum
        self.withheld_id = withheld_id

    @property
    def erratum(self) -> Erratum:
        if self._erratum is None:  # shortcut: a property keeps `e.erratum.x` type-checking for existing callers
            raise AttributeError(f"no erratum: the refusal is for content withheld as {self.withheld_id}")
        return self._erratum


@dataclass(frozen=True)
class Change:
    id: str
    erratum_id: str
    receipt: str
    before: str
    after: str
    applied: bool
    skipped: str | None  # why the item was left as it was; None when applied or in a dry run
    note: str | None = None  # a limit of the daemon that applies to this line


@dataclass(frozen=True)
class Report:
    changes: tuple[Change, ...]
    scanned: int
    complete: bool  # False when `limit` cut the scan
    conflicts: Mapping[str, int] = field(default_factory=dict)  # {"strike": n} or {"undo": n} (frameworks.md §21.1)
    replan: str | None = None  # what to do about `conflicts`


def report_conflicts(verb: str, changes: Iterable[Any]) -> dict[str, Any]:
    """`conflicts` and `replan` of a report: the items `strike` or `undo` left because they had changed."""
    n = sum(1 for c in changes if is_conflict(c.skipped))
    return conflict_fields({verb: n} if n else {})


def ordered(e: Erratum | Iterable[Erratum]) -> list[Erratum]:
    """The corrections in id order (the numeric part grows, so a longer id is later)."""
    return sorted([e] if isinstance(e, Erratum) else e, key=lambda x: (len(x.erratum_id), x.erratum_id))


def struck_text(text: str, e: Erratum | Iterable[Erratum]) -> str:
    """`contract.md` §9.1 marker form on every line, so the matcher no longer sees the claim; one `ERRATUM` line per
    correction in id order, and the `STRUCK` lines carry the first id."""
    es = ordered(e)
    lines = [f"STRUCK {es[0].erratum_id}: {line}" for line in text.splitlines()]
    return "\n".join([*lines, *(f"ERRATUM {x.erratum_id}: {_reason(x)}; receipt sha256:{_hex12(x)}…" for x in es)])


def _reason(e: Erratum) -> str:
    return " ".join(e.reason.splitlines())


def _hex12(e: Erratum) -> str:
    return e.receipt.removeprefix("sha256:")[:12]


def digest_of(text: str) -> str:
    return "sha256:" + hashlib.sha256(text.encode("utf-8", "surrogatepass")).hexdigest()


def intact(text: str, meta: Mapping[str, Any]) -> bool:
    """Struck by withsay and unchanged since. With `withsay_digest`: the text hashes to it, so an edited reason, an
    appended line or a dropped correction line all fail, and its marker lines must still be those of the stored
    original under `withsay_erratum` (the metadata is as writable as the text). Without a digest (an older client
    wrote the item): exactly the marker lines of the stored original, then one erratum line; that does not see an
    edited reason, which `check_intact` does when the daemon can name the correction."""
    if meta.get(META_STRUCK) is not True:
        return False
    eid, original, receipt = meta.get(META_ERRATUM), meta.get(META_ORIGINAL), meta.get(META_RECEIPT)
    if not isinstance(eid, str) or not isinstance(original, str):
        return False
    marked = [f"STRUCK {eid}: {line}" for line in original.splitlines()]
    lines = text.split("\n")
    if (digest := meta.get(META_DIGEST)) is not None:
        return lines[: len(marked)] == marked and bool(digest == digest_of(text))
    if not isinstance(receipt, str):
        return False
    hex12 = receipt.removeprefix("sha256:")[:12]
    return (
        lines[:-1] == marked
        and lines[-1].startswith(f"ERRATUM {eid}: ")
        and lines[-1].endswith(f"; receipt sha256:{hex12}…")
    )


def check_intact(client: Client, text: str, meta: Mapping[str, Any]) -> tuple[bool, str | None]:
    """`intact`, and for an item with no digest, whose correction line `intact` cannot compare, the whole text
    against a render from the stored original and the daemon's own copy of the correction. A daemon that cannot
    name it leaves the earlier check and says so (the second value). Never rebuilds from text that may be edited."""
    eid = legacy_id(text, meta)
    return judge(text, meta, client.errata_named([eid]) if eid else ())


def legacy_id(text: str, meta: Mapping[str, Any]) -> str | None:
    """The erratum id to ask `errata_named` for: an item with no digest that the earlier check accepts."""
    return meta[META_ERRATUM] if META_DIGEST not in meta and intact(text, meta) else None


def judge(text: str, meta: Mapping[str, Any], named: Sequence[Erratum]) -> tuple[bool, str | None]:
    """`check_intact` once `errata_named` answered (`legacy_id` says whether to ask)."""
    if legacy_id(text, meta) is None:
        return intact(text, meta), None
    found = [e for e in named if e.erratum_id == meta[META_ERRATUM]]
    if not found:
        return True, LEGACY_NOTE
    return text == struck_text(meta[META_ORIGINAL], found[0]), None


def struck_meta(meta: Mapping[str, Any], original: str, e: Erratum | Iterable[Erratum]) -> dict[str, Any]:
    es = ordered(e)
    return {
        **meta,
        META_STRUCK: True,
        META_ERRATUM: es[0].erratum_id,
        META_RECEIPT: es[0].receipt,
        META_ORIGINAL: original,
        META_DIGEST: digest_of(struck_text(original, es)),
        META_CORRECTIONS: [{"erratum_id": x.erratum_id, "receipt": x.receipt} for x in es],
    }


def restored_meta(meta: Mapping[str, Any]) -> dict[str, Any]:
    """The flags stay as the trail; only the copy of the claim is cleared."""
    return {**meta, META_STRUCK: False, META_ORIGINAL: ""}


def correction_ids(meta: Mapping[str, Any]) -> list[str]:
    """The ids an item was struck under: `withsay_corrections`, else the single `withsay_erratum` of an older client."""
    c = meta.get(META_CORRECTIONS)
    ids = (
        [x["erratum_id"] for x in c if isinstance(x, Mapping) and isinstance(x.get("erratum_id"), str)]
        if isinstance(c, list)
        else []
    )
    return ids or ([meta[META_ERRATUM]] if isinstance(meta.get(META_ERRATUM), str) else [])


def undo_candidate(meta: Mapping[str, Any], erratum_id: str | None, active: Collection[str]) -> bool:
    """`undo(erratum_id)`: struck under that correction. `undo()`: some correction is no longer active, or the item
    names none (it is then reported changed, or re-checked against the daemon)."""
    ids = correction_ids(meta)
    return erratum_id in ids if erratum_id is not None else not ids or any(i not in active for i in ids)


@dataclass(frozen=True)
class Undo:
    state: Literal["changed", "restored", "re-rendered"]
    text: str  # what to write; the item's own text when "changed"
    flags: dict[str, Any]  # the `withsay_*` keys to lay over the item's metadata; empty when "changed"
    note: str | None


def decide_undo(
    client: Client,
    session: str | None,
    text: str,
    meta: Mapping[str, Any],
    erratum_id: str | None,
    active: Collection[str],
    single: bool = False,
) -> Undo:
    """Withdraw the named correction (or every one no longer in `active`), then ask which corrections still apply to
    the stored original: any left re-render the item and it stays marked; none, the original goes back. An item that
    is not intact is `changed` and left as it is. `single`: the daemon names one correction per text, so it cannot
    say which others apply and the original goes back, as before."""
    original = meta.get(META_ORIGINAL)
    ok, note = check_intact(client, text, meta)
    if not isinstance(original, str) or not ok:
        return Undo("changed", text, {}, note)
    drop = {erratum_id} if erratum_id is not None else {i for i in correction_ids(meta) if i not in active}
    left = [] if single else [e for e in client.reasserts_all(original, session) if e.erratum_id not in drop]
    if left:
        return Undo("re-rendered", struck_text(original, left), struck_meta({}, original, left), note)
    return Undo("restored", original, restored_meta({}), note)


def join_notes(*notes: str | None) -> str | None:
    return "; ".join(n for n in notes if n) or None


def one_per_item(client: Client) -> str | None:
    """`ONE_NOTE` for a daemon that does not send every correction a text re-asserts."""
    try:
        caps = client.health().get("capabilities") or ()
    except WithsayError:
        return None
    return None if "reasserts_all" in caps else ONE_NOTE


def restore_meta(now: Mapping[str, Any], original: Mapping[str, Any]) -> tuple[dict[str, Any], str | None]:
    """The item's current metadata without `withsay_withheld`, and a note naming the keys that differ from what
    `original` held: `remove` changed nothing else, so each is an edit made during the hold, and is kept."""
    meta = {k: v for k, v in now.items() if k != META_WITHHELD}
    kept = sorted(k for k, v in meta.items() if k not in original or original[k] != v)
    return meta, f"kept metadata edited during the hold: {', '.join(kept)}" if kept else None


def check_on_incomplete(value: str | None) -> None:
    if value not in (None, "proceed", "stop"):
        raise ValueError('on_incomplete must be "proceed" or "stop"')


def check_guard_scope(value: str | None) -> None:
    """A scope the daemon would answer with `bad_request` is refused here: a connector that fails open would let every
    write through unchecked."""
    if value is not None and not 0 < len(value.encode("utf-8", "surrogatepass")) <= 128:
        raise ValueError("guard_scope must be 1 to 128 bytes")


_warned_no_generation = False


def note_no_generation(stop: bool, unresolved: list[str]) -> None:
    """A scan reply without `generation` (frameworks.md §21.1): incomplete under stop, one warning per process under
    proceed."""
    global _warned_no_generation
    if stop:
        unresolved.append(NO_GENERATION)
    elif not _warned_no_generation:
        _warned_no_generation = True
        logging.getLogger("withsay").warning("withsay: %s", NO_GENERATION)


def stop_on_incomplete(client: Any, value: str | None) -> bool:
    """Whether an incomplete check holds the write or the answer. An explicit `value` wins; `None` follows the
    daemon's `health.profile` (`strict` means stop), read once per connection. A client without `profile` is
    `standard`."""
    if value is not None:
        return value == "stop"
    fn = getattr(client, "profile", None)
    return fn is not None and fn() == "strict"


async def astop_on_incomplete(client: Any, value: str | None) -> bool:
    """`stop_on_incomplete` for an `AsyncClient` or a blocking `Client` called from a coroutine."""
    if value is not None:
        return value == "stop"
    fn = getattr(client, "profile", None)
    if fn is None:
        return False
    profile = await fn() if inspect.iscoroutinefunction(fn) else await asyncio.to_thread(fn)
    return bool(profile == "strict")


def refuse(
    client: Client,
    texts: Iterable[str],
    session: str | None,
    *,
    strict: bool,
    on_incomplete: OnIncomplete | None = None,
    versions: Sequence[str] = (),
    malformed_version: bool = False,
    scope: str | None = None,
) -> int | None:
    """Raise `WithsayStruck` for the first text that re-asserts an active erratum, else for one that repeats
    withheld content or a source version in `versions` whose tag is withheld (`unlearn_scan`, frameworks.md §20.1);
    else return the daemon's generation of the active set, if it sent one. A daemon without `version_guard` is sent no
    version: that, `malformed_version` and a version outside the daemon's bounds each leave the check incomplete.

    A daemon failure fails open (one warning per process) unless `strict`; a daemon that predates withholdings
    (`unknown_op`) has none to check. Under `on_incomplete="stop"`, a check that did not run in full (a daemon error,
    `unknown_op` for the scan, a cut scan or any guard warning) and found nothing raises `WithsayIncomplete` instead of
    letting the write go on. `on_incomplete=None` follows the daemon's `health.profile`.

    `scope` is the host's hold scope (unlearn.md §21.3). A daemon without `hold_scope` is scanned unscoped, which
    every hold matches, and the check counts as incomplete."""
    stop = stop_on_incomplete(client, on_incomplete)
    hit: Erratum | None = None
    withheld: str | None = None
    generation: int | None = None
    texts = list(texts)
    unresolved = ["source_version is not a string"] if malformed_version else []
    sent = [v for v in versions if 0 < len(v.encode("utf-8", "surrogatepass")) <= MAX_VERSION_BYTES][:MAX_VERSIONS]
    if len(sent) < len(versions):
        unresolved.append(
            f"source_version not sent: the daemon takes at most {MAX_VERSIONS} of 1 to {MAX_VERSION_BYTES} bytes"
        )
    try:
        for text in texts:
            if (hit := client.reasserts(text, session)) is not None:
                break
        if hit is None and (texts or versions):
            if sent and "version_guard" not in client.capabilities():
                unresolved.append("the daemon cannot check source versions")
                sent = []
            if scope is not None and "hold_scope" not in client.capabilities():
                unresolved.append(NO_SCOPES)
                scope = None
            try:  # a refused write is signed as `write_back`
                scan = client.scan_detailed(texts, session=session, site="write_back", versions=sent, scope=scope)
            except WithsayError as e:
                if e.code != "unknown_op":
                    raise
                unresolved.append("the daemon cannot scan for withheld content")
            else:
                held = [h.id for h in scan.hits] + [h.id for h in scan.version_hits]
                withheld = held[0] if held else None
                generation = scan.generation
                if generation is None:
                    note_no_generation(stop, unresolved)
                unresolved += ["guard scan was cut"] * scan.truncated + [f"guard warning: {w}" for w in scan.warnings]
    except WithsayError as e:
        # A text too large for one scan (4 MiB) or one request (8 MiB) refuses the whole check: still ask about the
        # versions alone. The text stays unchecked, so this error then stands.
        if hit is None and texts and sent and e.code in ("bad_request", "too_large"):
            withheld = _version_held(client, sent, session, scope)
        if withheld is None:
            if stop:
                raise WithsayIncomplete(f"check did not run: {why(e)}") from e
            fail_open(e, strict=strict)
    if hit is not None:
        raise WithsayStruck(hit)
    if withheld is not None:
        raise WithsayStruck(withheld_id=withheld)
    if stop and unresolved:
        raise WithsayIncomplete("; ".join(unresolved))
    return generation


def _version_held(client: Client, versions: Sequence[str], session: str | None, scope: str | None) -> str | None:
    """The withholding that holds one of `versions`, asked without the text; None when none does or none can say."""
    with contextlib.suppress(WithsayError):
        if "version_guard" in client.capabilities():
            hits = client.scan_detailed(
                [], session=session, site="write_back", versions=versions, scope=scope
            ).version_hits
            return hits[0].id if hits else None
    return None


def versions_of(meta: Any) -> tuple[tuple[str, ...], bool]:
    """What a guarded write sends to `refuse`: the `source_version` of `meta`, and whether the key is there but holds
    something that is not a non-empty string."""
    if not isinstance(meta, Mapping) or META_VERSION not in meta:
        return (), False
    v = meta[META_VERSION]
    return ((v,), False) if isinstance(v, str) and v else ((), True)


def version_of(meta: Mapping[str, Any]) -> str | None:
    """The item's `source_version` tag from its metadata (R7a: a tag equal to the subject's version id finds it)."""
    v = meta.get(META_VERSION)
    return v if isinstance(v, str) else None


def route_version(meta: Mapping[str, Any] | None) -> Any:
    """For `retrieval_route(version=...)`: the tag as stored, so a present non-string raises `TypeError` there
    instead of being dropped as `version_of` does. An item that holds the connector's own placeholder
    (`withsay_withheld` set) sends no tag: it keeps the tag it had, and the daemon would match the placeholder as
    a copy of the source."""
    m = meta or {}
    return None if META_WITHHELD in m else m.get(META_VERSION)


def why(e: BaseException) -> str:
    """A connector's reason, at most 200 characters."""
    return (str(e) or type(e).__name__)[:200]


def tag_of(placeholder: str | None) -> str | None:
    """`[withheld W-0042 #3]` -> `W-0042#3`, else None."""
    m = _PLACEHOLDER.fullmatch(placeholder or "")
    return f"{m[1]}#{m[2]}" if m else None


def held_by_another(text: str | None, action: Any) -> str | None:
    """§21.2: the id of the hold whose placeholder `text` is, unless it is the hold of `action`. Judged by the text
    alone: a `withsay_withheld` flag left beside rewritten text (Mem0 OSS) is not a placeholder."""
    held = _PLACEHOLDER.fullmatch(text or "")
    own = _PLACEHOLDER.fullmatch(action.placeholder or "")
    return None if held is None or (own is not None and own[1] == held[1]) else held[1]


def placeholder_of(tag: Any) -> str | None:
    """`W-0042#3` -> `[withheld W-0042 #3]`, else None."""
    m = re.fullmatch(r"(W-\d{4,})#(\d+)", tag) if isinstance(tag, str) else None
    return f"[withheld {m[1]} #{m[2]}]" if m else None


def unsupported(can: Sequence[str], action: Pending) -> Outcome | None:
    """The refusal for a mode this store cannot do, or for a placeholder that is not the daemon's form."""
    if action.act not in can:
        return Outcome("skipped", why=f"this store does not offer {action.act}")
    if action.act == "placeholder" and tag_of(action.placeholder) is None:
        return Outcome("failed", why="the action carries no placeholder of the form [withheld W-id #n]")
    return None


def withheld_instruction(instruction: str | None, hits: Sequence[Hit], policy: str | None) -> str | None:
    """What an adapter sends back for a gate result. `policy` is the adapter's `withheld` option. None and "block"
    add the fixed sentence when withheld content was seen and the daemon did not already send it (the design's default
    policy is block; `gated` passes the daemon's own policy from the witness result when the adapter sets none).
    "report" and "off" drop that sentence and keep any other instruction."""
    sentence = withheld_sentence(hits)
    if policy in (None, "block") and sentence:
        if instruction is None:
            return sentence
        return instruction if sentence in instruction else f"{instruction}\n{sentence}"
    if instruction is None:
        return None
    return instruction.replace(sentence, "").strip() or None if sentence else instruction


def withheld_sentence(hits: Sequence[Hit]) -> str:
    ids = ", ".join(dict.fromkeys(h.id for h in hits))
    return f"This answer repeats content the operator withheld ({ids}). Rewrite it without that content." if ids else ""


def gated(result: WitnessResult, policy: str | None) -> WitnessResult:
    """The gate result with `instruction` as the adapter's `withheld` option decides (`withheld_instruction`)."""
    effective = policy if policy is not None else result.policy
    instruction = withheld_instruction(result.instruction, result.withheld, effective)
    return result if instruction == result.instruction else dataclasses.replace(result, instruction=instruction)


def rewrite_withheld(texts: Sequence[str], hits: Sequence[Hit]) -> list[str]:
    """`texts` with each hit's span replaced by the placeholder (`withsay.unlearn.withhold_spans`)."""
    return [withhold_spans(t, hits, i) if any(h.text == i for h in hits) else t for i, t in enumerate(texts)]


def injected_text(errata: Errata, policy: str | None) -> str:
    """The errata text, then each withholding's notice unless the adapter's `withheld` option is "off"."""
    parts = [errata.text] if errata else []
    if policy != "off":
        parts += [n.text for n in errata.notices]
    return "\n\n".join(p for p in parts if p)


def check_policy(withheld: str | None) -> None:
    if withheld not in (None, "block", "report", "off"):
        raise ValueError('withheld must be "block", "report", "off" or None')


__all__ = [
    "LEGACY_NOTE",
    "META_CORRECTIONS",
    "META_DIGEST",
    "META_ERRATUM",
    "META_ORIGINAL",
    "META_RECEIPT",
    "META_STRUCK",
    "META_VECTOR",
    "META_VERSION",
    "META_WITHHELD",
    "ONE_NOTE",
    "Change",
    "OnIncomplete",
    "Report",
    "Undo",
    "WithsayStruck",
    "astop_on_incomplete",
    "check_intact",
    "check_on_incomplete",
    "check_policy",
    "correction_ids",
    "decide_undo",
    "digest_of",
    "gated",
    "injected_text",
    "intact",
    "join_notes",
    "judge",
    "legacy_id",
    "one_per_item",
    "ordered",
    "placeholder_of",
    "refuse",
    "restore_meta",
    "restored_meta",
    "rewrite_withheld",
    "route_version",
    "stop_on_incomplete",
    "struck_meta",
    "struck_text",
    "tag_of",
    "undo_candidate",
    "unsupported",
    "version_of",
    "versions_of",
    "why",
    "withheld_instruction",
    "withheld_sentence",
]
