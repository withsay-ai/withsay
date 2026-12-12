"""Shared strike core of the memory connectors (frameworks.md §15.2): marker text, flags, write-back refusal.

Imports only the client core and the stdlib-only `unlearn` types. Every connector strikes, undoes and refuses with
these, so the marker is the same byte for byte in every store and in both clients
(`spec/conformance/strike/marker.json`).
"""

from __future__ import annotations

import dataclasses
import re
from collections.abc import Iterable, Mapping, Sequence
from dataclasses import dataclass
from typing import Any

from ._proto import Errata, Erratum, Hit, WithsayError, WitnessResult
from .client import Client, fail_open
from .unlearn import Outcome, Pending, withhold_spans

META_STRUCK, META_ERRATUM, META_RECEIPT, META_ORIGINAL = (
    "withsay_struck",
    "withsay_erratum",
    "withsay_receipt",
    "withsay_original",
)


META_VERSION = "source_version"  # a store's own version tag: `Item.source_version` when it is a string
META_WITHHELD = "withsay_withheld"  # "W-0042#3": the withholding and the action that wrote the placeholder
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


@dataclass(frozen=True)
class Report:
    changes: tuple[Change, ...]
    scanned: int
    complete: bool  # False when `limit` cut the scan


def struck_text(text: str, e: Erratum) -> str:
    """`contract.md` §9.1 marker form on every line, so the matcher no longer sees the claim."""
    hex12 = e.receipt.removeprefix("sha256:")[:12]
    reason = " ".join(e.reason.splitlines())
    lines = [f"STRUCK {e.erratum_id}: {line}" for line in text.splitlines()]
    return "\n".join([*lines, f"ERRATUM {e.erratum_id}: {reason}; receipt sha256:{hex12}…"])


def intact(text: str, meta: Mapping[str, Any]) -> bool:
    """Struck by withsay and unchanged since: exactly the marker lines of the stored original, then the erratum line.
    Anything added, removed or edited after the strike makes it False, so undo reports it as changed."""
    eid, original, receipt = meta.get(META_ERRATUM), meta.get(META_ORIGINAL), meta.get(META_RECEIPT)
    if meta.get(META_STRUCK) is not True or not all(isinstance(v, str) for v in (eid, original, receipt)):
        return False
    *body, last = text.split("\n")
    hex12 = str(receipt).removeprefix("sha256:")[:12]
    return (
        body == [f"STRUCK {eid}: {line}" for line in str(original).splitlines()]
        and last.startswith(f"ERRATUM {eid}: ")
        and last.endswith(f"; receipt sha256:{hex12}…")
    )


def struck_meta(meta: Mapping[str, Any], original: str, e: Erratum) -> dict[str, Any]:
    return {**meta, META_STRUCK: True, META_ERRATUM: e.erratum_id, META_RECEIPT: e.receipt, META_ORIGINAL: original}


def restored_meta(meta: Mapping[str, Any]) -> dict[str, Any]:
    """The flags stay as the trail; only the copy of the claim is cleared."""
    return {**meta, META_STRUCK: False, META_ORIGINAL: ""}


def refuse(client: Client, texts: Iterable[str], session: str | None, *, strict: bool) -> None:
    """Raise `WithsayStruck` for the first text that re-asserts an active erratum, else for one that repeats
    withheld content (`unlearn_scan`). A daemon failure fails open (one warning per process) unless `strict`; a
    daemon that predates withholdings (`unknown_op`) has none to check."""
    hit: Erratum | None = None
    hits: Sequence[Hit] = ()
    texts = list(texts)
    try:
        for text in texts:
            if (hit := client.reasserts(text, session)) is not None:
                break
        if hit is None and texts:
            hits = _scan_or_none(client.scan, texts, session)  # a refused write: signed as `write_back`
    except WithsayError as e:
        fail_open(e, strict=strict)
    if hit is not None:
        raise WithsayStruck(hit)
    if hits:
        raise WithsayStruck(withheld_id=hits[0].id)


def _scan_or_none(scan: Any, texts: list[str], session: str | None) -> Sequence[Hit]:
    try:
        return tuple(scan(texts, session=session, site="write_back"))
    except WithsayError as e:
        if e.code == "unknown_op":
            return ()
        raise


def version_of(meta: Mapping[str, Any]) -> str | None:
    """The item's `source_version` tag from its metadata (R7a: a tag equal to the subject's version id finds it)."""
    v = meta.get(META_VERSION)
    return v if isinstance(v, str) else None


def why(e: BaseException) -> str:
    """A connector's reason, at most 200 characters."""
    return (str(e) or type(e).__name__)[:200]


def tag_of(placeholder: str | None) -> str | None:
    """`[withheld W-0042 #3]` -> `W-0042#3`, else None."""
    m = _PLACEHOLDER.fullmatch(placeholder or "")
    return f"{m[1]}#{m[2]}" if m else None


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
    "META_ERRATUM",
    "META_ORIGINAL",
    "META_RECEIPT",
    "META_STRUCK",
    "META_VECTOR",
    "META_VERSION",
    "META_WITHHELD",
    "Change",
    "Report",
    "WithsayStruck",
    "check_policy",
    "gated",
    "injected_text",
    "intact",
    "placeholder_of",
    "refuse",
    "restored_meta",
    "rewrite_withheld",
    "struck_meta",
    "struck_text",
    "tag_of",
    "unsupported",
    "version_of",
    "why",
    "withheld_instruction",
    "withheld_sentence",
]
