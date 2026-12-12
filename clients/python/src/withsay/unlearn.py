"""Withholding: the client side of the `unlearn_*` ops.

Withsay changes no model. A withholding replaces a subject with a placeholder in the channels the caller shows it,
checks text for the subject, signs what it did and keeps what it replaced in a local vault so it can be put back.
Nothing here calls a store's package, and no daemon error is swallowed (R17): a `WithsayError` reaches the caller.
A result has no success flag and no truth value on purpose: read `status` and the three lists.

Phase 0: this file holds the connector interface and the data types only; the function bodies belong to the Python
package. Standard library only.
"""

from __future__ import annotations

from collections.abc import Mapping, Sequence
from dataclasses import dataclass, field
from typing import Any, Protocol

from ._proto import Hit
from .client import AsyncClient, Client
from .revocation import Control

__all__ = [
    "HEADER",
    "NOT_REACHED",
    "Applied",
    "Connector",
    "Hit",
    "Item",
    "Manifest",
    "Original",
    "Outcome",
    "Pending",
    "Plan",
    "Restored",
    "Result",
    "Scan",
    "Subject",
    "aapply",
    "aplan",
    "apply",
    "arestore",
    "ascan",
    "ashow",
    "averify",
    "plan",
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
    "stores, files and namespaces not passed to the plan",
    "backups, snapshots, replicas and git history",
    "logs, traces and exports written before the withholding",
    "other machines, clones and tenants",
    "anything a person remembers or copied by hand",
)


@dataclass(frozen=True)
class Subject:
    """What the caller withholds: its `text` (the daemon hashes it) or only its `sha256`, and 1 to 16 explicit
    `markers` of 12 to 512 folded characters. No marker is derived from a document automatically."""

    id: str
    text: str | None = None
    sha256: str | None = None
    markers: Sequence[str] = ()
    tags: Sequence[str] = ()
    scope: str = "local"
    purpose: str | None = None
    derived: Sequence[str] = ()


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
    """What a connector did. `state`: `applied`, `skipped`, `failed`, `restored`, `restored_new_id` or `not_restored`.
    `readback` is the item's text as the connector read it after its write; `new_id` is set by a store that
    assigned a new id on re-insert."""

    state: str
    readback: str | None = None
    why: str | None = None
    new_id: str | None = None


class Connector(Protocol):
    """A store the caller can act on. A connector's methods may be coroutines when used through the async twins."""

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


@dataclass(frozen=True)
class Applied:
    """The result of `apply`. `status`: `applied`, `partly_applied`, `restored`, `partly_restored` or `released`."""

    status: str
    id: str
    recovery: str  # "vault", "vault_encrypted" or "none"
    acted: tuple[Mapping[str, Any], ...]
    looked_at: tuple[Mapping[str, Any], ...]
    not_reached: tuple[Mapping[str, Any], ...]
    never: tuple[str, ...]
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
    raw: Mapping[str, Any]


@dataclass(frozen=True)
class Restored:
    """The result of `restore`; the same lists as `Applied`."""

    status: str
    id: str
    recovery: str
    acted: tuple[Mapping[str, Any], ...]
    looked_at: tuple[Mapping[str, Any], ...]
    not_reached: tuple[Mapping[str, Any], ...]
    never: tuple[str, ...]
    raw: Mapping[str, Any]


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


# --- functions: bodies are the Python package's -----------------------------------------------------------------

_PHASE_0 = "withholding client: phase 0 holds the interface and data types only"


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
    raise NotImplementedError(_PHASE_0)


def apply(client: Client, plan: Plan | str, connectors: Sequence[Connector] = ()) -> Applied:
    """`plan` is a `Plan` or a draft id."""
    raise NotImplementedError(_PHASE_0)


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
    raise NotImplementedError(_PHASE_0)


def restore(
    client: Client,
    id: str,
    connectors: Sequence[Connector] = (),
    *,
    channels: Sequence[str] | None = None,
    dry_run: bool = False,
    release_only: bool = False,
) -> Restored:
    raise NotImplementedError(_PHASE_0)


def show(client: Client, id: str | None = None) -> Manifest | tuple[Manifest, ...]:
    """`None`: every withholding."""
    raise NotImplementedError(_PHASE_0)


def scan(client: Client, texts: Sequence[str], *, session: str | None = None, record: bool = True) -> tuple[Hit, ...]:
    raise NotImplementedError(_PHASE_0)


def withhold_spans(text: str, hits: Sequence[Hit], index: int) -> str:
    """Put the placeholder into the byte ranges of `hits` that belong to `texts[index]`."""
    raise NotImplementedError(_PHASE_0)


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
    raise NotImplementedError(_PHASE_0)


async def aapply(client: AsyncClient, plan: Plan | str, connectors: Sequence[Connector] = ()) -> Applied:
    raise NotImplementedError(_PHASE_0)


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
    raise NotImplementedError(_PHASE_0)


async def arestore(
    client: AsyncClient,
    id: str,
    connectors: Sequence[Connector] = (),
    *,
    channels: Sequence[str] | None = None,
    dry_run: bool = False,
    release_only: bool = False,
) -> Restored:
    raise NotImplementedError(_PHASE_0)


async def ashow(client: AsyncClient, id: str | None = None) -> Manifest | tuple[Manifest, ...]:
    raise NotImplementedError(_PHASE_0)


async def ascan(
    client: AsyncClient, texts: Sequence[str], *, session: str | None = None, record: bool = True
) -> tuple[Hit, ...]:
    raise NotImplementedError(_PHASE_0)
