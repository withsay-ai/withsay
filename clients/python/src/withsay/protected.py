"""Protected delivery, policy `verified-action/1` (frameworks.md §20.2) and, with an option of §21,
`verified-action/2`: may the host say the operation is done?

No SDK import. `decide` reads the host's own trace and the daemon's `witness` result against the intents the host
declared. It never evaluates a `done` condition itself, and it delivers only when nothing is left open.
"""

from __future__ import annotations

import asyncio
import dataclasses
import hashlib
import inspect
import json
import logging
import os
import threading
import uuid
from collections.abc import Awaitable, Callable, Mapping, Sequence
from dataclasses import dataclass, field
from pathlib import Path
from typing import TYPE_CHECKING, Any, Literal, Protocol

from ._proto import WithsayError, WitnessResult
from .claims import REPORT_COMPLETION_NAME

if TYPE_CHECKING:
    from .client import AsyncClient, Client

POLICY = "verified-action/1"
POLICY_2 = "verified-action/2"  # an option of §21.2 or §21.3 was used
MIN_EVIDENCE = "E3"
FALLBACK = "We could not confirm the requested change."
HARNESS = "openai-agents"  # of the one adapter that has `run_protected`
_MAX_RECEIPTS = 64  # per `receipt_get`
# Reasons neither the trace nor a later result can show again.
_STICKY = frozenset({"target_not_authorized", "params_not_authorized", "exhausted"})
log = logging.getLogger("withsay")


@dataclass(frozen=True)
class Intent:
    operation_id: str  # host-chosen, opaque, the same on every retry
    tool: str  # the one tool allowed to perform it
    target: str  # canonical id; compared byte for byte
    scope: str | None = None  # recorded in the digest only
    # The approved arguments other than `id_arg` and `idempotency_arg` (§21.3): a call with others is not run.
    params: Mapping[str, Any] | None = field(default=None, hash=False)

    @property
    def digest(self) -> str:
        parts = [self.operation_id, self.tool, self.target, self.scope]
        if self.params is not None:
            parts.append(json.dumps(dict(self.params), sort_keys=True, separators=(",", ":"), ensure_ascii=False))
        return _sha256(json.dumps(parts, separators=(",", ":"), ensure_ascii=False))


@dataclass(frozen=True)
class Item:
    intent: Intent
    state: str  # "succeeded" | "rejected" | "pending" | "unknown" | "not_attempted"
    reasons: tuple[str, ...]
    claim_id: str | None
    receipt: str | None


@dataclass(frozen=True)
class Decision:
    status: str  # "deliver" | "hold" | "pending" | "corrected"
    reasons: tuple[str, ...]  # sorted, unique
    text: str  # the only text the host may show
    items: tuple[Item, ...]
    candidate: str | None  # the model's own final text, for diagnosis; never shown
    result: WitnessResult | None
    policy: str
    response_sha256: str
    evidence: str = "observational"  # the requirement the decision was made under
    trace: Mapping[str, Any] | None = field(default=None, repr=False, compare=False)  # restricted: never shown
    session: str | None = None  # the label `witness` was sent
    started_at: str | None = None  # RFC 3339, UTC, whole seconds
    replayed: bool = False  # the stored decision of an operation already done: nothing ran
    retry_after_ms: int | None = None  # a `busy` or `timeout` daemon's own word on when to try again (§21.5)


class OperationStore(Protocol):
    """Which operations have run (§21.3). `begin` must be atomic: two callers never both get "new"."""

    def begin(self, operation_id: str, digest: str) -> Literal["new", "done", "in_flight", "conflict"]: ...
    def finish(self, operation_id: str, digest: str, decision_json: str) -> None: ...
    def get(self, operation_id: str) -> str | None: ...


def _known(digest: str, stored: str, decision: str | None) -> Literal["done", "in_flight", "conflict"]:
    if digest != stored:
        return "conflict"
    return "in_flight" if decision is None else "done"


class MemoryOperations:
    """An `OperationStore` in one process, thread-safe; it forgets on restart."""

    def __init__(self) -> None:
        self._lock = threading.Lock()
        self._ops: dict[str, tuple[str, str | None]] = {}

    def begin(self, operation_id: str, digest: str) -> Literal["new", "done", "in_flight", "conflict"]:
        with self._lock:
            entry = self._ops.get(operation_id)
            if entry is None:
                self._ops[operation_id] = digest, None
                return "new"
            return _known(digest, *entry)

    def finish(self, operation_id: str, digest: str, decision_json: str) -> None:
        with self._lock:
            if self._ops.get(operation_id, (digest, None))[0] != digest:
                raise ValueError(f"operation {operation_id!r} was begun with another digest")
            self._ops[operation_id] = digest, decision_json

    def get(self, operation_id: str) -> str | None:
        with self._lock:
            return self._ops.get(operation_id, ("", None))[1]


class FileOperations:
    """An `OperationStore` with one file per operation, created with `O_EXCL` and synced, so it holds across processes
    and restarts. The files hold decisions: keep the directory private. A file that cannot be read is "in_flight"."""

    def __init__(self, directory: str | os.PathLike[str]) -> None:
        self._dir = Path(directory)
        self._dir.mkdir(mode=0o700, parents=True, exist_ok=True)

    def _path(self, operation_id: str) -> Path:
        return self._dir / f"{hashlib.sha256(operation_id.encode('utf-8', 'surrogatepass')).hexdigest()}.json"

    @staticmethod
    def _read(path: Path) -> tuple[str, str | None] | None:
        try:
            entry = json.loads(path.read_text("utf-8"))
            return entry["digest"], entry["decision"]
        except (OSError, ValueError, KeyError, TypeError):
            return None

    def _write(self, path: Path, digest: str, decision_json: str | None) -> None:
        """Create `path`, which must not exist, and sync it."""
        with os.fdopen(os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600), "w", encoding="utf-8") as f:
            json.dump({"digest": digest, "decision": decision_json}, f)
            f.flush()
            os.fsync(f.fileno())

    def _sync(self) -> None:
        if os.name != "nt":  # a directory cannot be opened there
            fd = os.open(self._dir, os.O_RDONLY)
            try:
                os.fsync(fd)
            finally:
                os.close(fd)

    def begin(self, operation_id: str, digest: str) -> Literal["new", "done", "in_flight", "conflict"]:
        path = self._path(operation_id)
        try:
            self._write(path, digest, None)
        except FileExistsError:
            entry = self._read(path)
            return "in_flight" if entry is None else _known(digest, *entry)
        self._sync()
        return "new"

    def finish(self, operation_id: str, digest: str, decision_json: str) -> None:
        path = self._path(operation_id)
        entry = self._read(path)
        if entry is not None and entry[0] != digest:
            raise ValueError(f"operation {operation_id!r} was begun with another digest")
        new = path.with_suffix(f".{uuid.uuid4().hex}.tmp")
        self._write(new, digest, decision_json)
        os.replace(new, path)
        self._sync()

    def get(self, operation_id: str) -> str | None:
        entry = self._read(self._path(operation_id))
        return None if entry is None else entry[1]


def _dump(decision: Decision) -> str:
    """A decision as the operation store keeps it. The trace is kept only where `reconcile_evidence` can use it."""
    doc = {f.name: getattr(decision, f.name) for f in dataclasses.fields(decision) if f.name != "replayed"}
    doc["items"] = [
        {**vars(i), "intent": {**vars(i.intent), "params": None if i.intent.params is None else dict(i.intent.params)}}
        for i in decision.items
    ]
    doc["result"] = None if decision.result is None else decision.result.to_dict()
    if decision.evidence == "observational":
        doc["trace"] = None
    return json.dumps(doc)


def _load(text: str) -> Decision:
    doc = json.loads(text)
    doc["items"] = tuple(
        Item(Intent(**i["intent"]), i["state"], tuple(i["reasons"]), i["claim_id"], i["receipt"]) for i in doc["items"]
    )
    doc["reasons"] = tuple(doc["reasons"])
    doc["result"] = None if doc["result"] is None else WitnessResult.from_dict(doc["result"])
    return Decision(**doc, replayed=True)


def _sha256(text: str) -> str:
    return hashlib.sha256(text.encode()).hexdigest()


def _lookalike(call: Mapping[str, Any], intent: Intent, id_arg: str) -> bool:
    """A call of the intent's tool whose id differs from the target only in case or punctuation (§3.7, §11.14)."""
    args = call.get("args")
    if call["tool"] != intent.tool or not isinstance(args, dict) or id_arg not in args:
        return False
    given = str(args[id_arg])
    return given != intent.target and (given.lower() == intent.target.lower() or _norm(given) == _norm(intent.target))


def daemon_name(name: str) -> str:
    """The tool name as the daemon reads it: without a leading `mcp__<server>__` (withsay-tier0 `stripped`)."""
    parts = name[5:].split("__", 1) if name.startswith("mcp__") else []
    return parts[1] if len(parts) == 2 else name


def _norm(s: str) -> str:
    """The daemon's `norm` (withsay-tier0): the ASCII letters and digits of `s`, lower-cased."""
    return "".join(c for c in s if c.isascii() and c.isalnum()).lower()


def _tool_key(name: str) -> str:
    """Two tool names with one key are one tool to the daemon."""
    return _norm(daemon_name(name))


def check_intents(intents: Sequence[Intent], contracts: Mapping[str, Mapping[str, Any]]) -> None:
    """`ValueError` for options under which the gate could not hold: raise before anything runs."""
    for name, contract in contracts.items():
        if not isinstance(contract, Mapping):
            raise ValueError(f"contract of {name!r} must be a tool contract object, not {type(contract).__name__}")
        if contract.get("effect") == "write":
            id_arg = contract.get("id_arg")
            if not (isinstance(id_arg, str) and id_arg and contract.get("done")):
                raise ValueError(f"write contract of {name!r} needs id_arg and done")
            key = contract.get("idempotency_arg")
            if key is not None and not (isinstance(key, str) and key and key != id_arg):
                raise ValueError(f"idempotency_arg of {name!r} must name an argument other than id_arg")
            status = contract.get("status")
            if status is not None and not (
                isinstance(status, Mapping)
                and all(isinstance(status.get(k), str) and status[k] for k in ("tool", "id_arg"))
                and status.get("done")
            ):
                raise ValueError(f"status of {name!r} needs tool, id_arg and done")
    if not intents:
        raise ValueError("at least one intent is needed: with none there is nothing to confirm")
    for i in intents:
        if not all(isinstance(v, str) and v for v in (i.operation_id, i.tool, i.target)):
            raise ValueError(f"intent operation_id, tool and target must be non-empty strings: {i!r}")
        if contracts.get(i.tool, {}).get("effect") != "write":
            raise ValueError(f"intent tool {i.tool!r} needs a contract with effect 'write'")
        if not _norm(i.target):
            raise ValueError(f"intent target needs an ASCII letter or digit: the daemon compares nothing else: {i!r}")
        if i.params is not None:
            try:
                if not isinstance(i.params, Mapping):
                    raise TypeError("not a mapping")
                json.dumps(dict(i.params), sort_keys=True, allow_nan=False)
            except (TypeError, ValueError) as e:
                raise ValueError(f"intent params must be a JSON object: {e}") from e
    # The daemon reads two targets as one when they are equal lower-cased or by `norm`: one call would satisfy both.
    for key in (str.lower, _norm):
        if len({(i.tool, key(i.target)) for i in intents}) != len(intents):
            raise ValueError("two intents name the same tool and target, as the daemon compares them")
    for tool in {i.tool for i in intents}:
        if other := next((k for k in contracts if k != tool and _tool_key(k) == _tool_key(tool)), None):
            raise ValueError(f"contracts {tool!r} and {other!r} are one tool to the daemon")


def operation_of(intents: Sequence[Intent]) -> str:
    """The run's `context.operation` (§21.2): 32 hex of sha256 over the intent digests, sorted."""
    return _sha256("".join(sorted(i.digest for i in intents)))[:32]


def decide(
    intents: Sequence[Intent],
    contracts: Mapping[str, Mapping[str, Any]],
    trace: Mapping[str, Any],
    result: WitnessResult | None,
    *,
    render: Callable[[tuple[Item, ...]], str],
    fallback: str = FALLBACK,
    candidate: str | None = None,
    exhausted: bool = False,
    refused: Sequence[tuple[str, str]] = (),
    evidence: str = "observational",
    receipts: Mapping[str, Mapping[str, Any]] | None = None,
    started_at: str | None = None,
    session: str | None = None,
) -> Decision:
    """`receipts` is the `receipts` member of a `receipt_get` reply. With `evidence="receipt_required"` every matched
    verdict needs one that was recorded for this `session`, these intents and this trace, not before `started_at`."""
    check_intents(intents, contracts)
    if evidence not in ("observational", "receipt_required"):
        raise ValueError('evidence must be "observational" or "receipt_required"')
    calls = trace.get("calls") or []
    claims: list[Any] | None = None
    for c in calls:
        if daemon_name(c["tool"]) == REPORT_COMPLETION_NAME:  # the daemon reads the last such call
            args = c.get("args")
            got = args.get("claims") if isinstance(args, dict) else None
            claims = got if isinstance(got, list) else None  # the last report wins, even a broken one
    verdicts = () if result is None else result.verdicts

    run: set[str] = set()  # reasons about the whole run
    if result is None:
        run.add("witness_unavailable")
    else:
        if result.unresolved:
            run.add("check_incomplete")
        if result.withheld and result.policy != "report":
            run.add("withheld_content")
    if trace.get("coverage") != "full":
        run.add("trace_partial")
    if claims is None:
        run.add("no_report")
    elif result is not None and claims and result.claims_source != "report_completion":
        run.add("check_incomplete")
        verdicts = ()  # the daemon could not read the report: these are about claims it made itself
    elif result is not None and len(verdicts) != len(claims):
        run.add("check_incomplete")
    if evidence == "receipt_required" and result is not None:
        matched = [verdicts[n] for i in intents for n in _claims_of(i, claims or []) if n < len(verdicts)]
        run |= _evidence_reasons(result, matched, receipts or {}, session, operation_of(intents), started_at)
    held = bool(run)
    reported_nothing = claims == []
    claims = claims or []

    # The names whose call could give a verdict E3: only a `done` condition does, found as the daemon finds it.
    provers = {
        name
        for name in (c["tool"] for c in calls)
        if (contracts.get(name) or contracts.get(daemon_name(name)) or {}).get("done")
    }
    items = tuple(_item(i, contracts[i.tool]["id_arg"], calls, claims, verdicts, provers) for i in intents)

    targets = [i.target for i in intents]
    if any(not (isinstance(c, dict) and c.get("id") in targets) for c in claims):
        run.add("extra_claims")
    if refused:
        run.add("target_not_authorized")
    if exhausted:
        run.add("exhausted")

    states = {i.state for i in items}
    if not run and states == {"succeeded"}:
        status = "deliver"
    elif not held and reported_nothing and states == {"not_attempted"}:
        status = "corrected"
    elif not held and "pending" in states and not states & {"rejected", "unknown"}:
        status = "pending"
    else:
        status = "hold"
    if "succeeded" in states and states != {"succeeded"}:
        run.add("partial")
    reasons = run.union(*(i.reasons for i in items))
    text = render(items) if status == "deliver" else fallback
    opted = evidence != "observational" or _uses_options(intents, contracts)
    policy = POLICY_2 if opted else POLICY
    return Decision(status, tuple(sorted(reasons)), text, items, candidate, result, policy, _sha256(text),
                    evidence, trace, session, started_at)  # fmt: skip


def _uses_options(intents: Sequence[Intent], contracts: Mapping[str, Mapping[str, Any]]) -> bool:
    """Whether an intent or a contract uses an option of §21.3."""
    return any(i.params is not None for i in intents) or any(
        k in c for c in contracts.values() for k in ("status", "idempotency_arg")
    )


def _daemon_contracts(
    contracts: Mapping[str, Mapping[str, Any]], capabilities: Sequence[str] | frozenset[str]
) -> dict[str, dict[str, Any]]:
    """The contracts as the daemon is sent them: without the SDK's own key, and `status` only where it is read."""
    drop = {"idempotency_arg"} | (set() if "status_contract" in capabilities else {"status"})
    return {name: {k: v for k, v in c.items() if k not in drop} for name, c in contracts.items()}


def _claims_of(intent: Intent, claims: Sequence[Any]) -> list[int]:
    """The indexes of the claims that name this intent."""
    return [
        n
        for n, c in enumerate(claims)
        if isinstance(c, dict) and c.get("id") == intent.target and c.get("tool") in (None, intent.tool)
    ]


def _evidence_reasons(
    result: WitnessResult,
    matched: Sequence[Any],
    receipts: Mapping[str, Mapping[str, Any]],
    session: str | None,
    operation: str,
    started_at: str | None,
) -> set[str]:
    """`receipt_required` (§21.2): why the recorded evidence does not bind to this run."""
    why = set() if result.recorded else {"recording_failed"}
    if session is None:
        why.add("receipt_mismatch")
    for v in matched:
        entry = receipts.get(v.receipt) if v.receipt else None
        if not isinstance(entry, Mapping):
            why.add("missing_receipt")
            continue
        if (session is not None and entry.get("session") != session) or entry.get("operation") != operation:
            why.add("receipt_mismatch")
        at = entry.get("recorded_at")  # both times are UTC with whole seconds, so they compare as text
        early = not isinstance(at, str) or (started_at is not None and at < started_at)
        if early or entry.get("trace_sha256") != result.trace_sha256:
            why.add("stale_evidence")
    return why


def _item(
    intent: Intent,
    id_arg: str,
    calls: Sequence[Mapping[str, Any]],
    claims: Sequence[Any],
    verdicts: Sequence[Any],
    provers: set[str],
) -> Item:
    why: set[str] = set()
    state = None
    mine = [
        c
        for c in calls
        if c["tool"] == intent.tool
        and isinstance(c.get("args"), dict)
        and id_arg in c["args"]
        and str(c["args"][id_arg]) == intent.target
    ]
    matched = _claims_of(intent, claims)
    # The right call beside one whose id differs only in case or punctuation: which the claim means is not known.
    if mine and any(_lookalike(c, intent, id_arg) for c in calls):
        why.add("target_ambiguous")
    # A later status read settled a write that was pending or had no reply (§21.3).
    settled = any(
        n < len(verdicts)
        and (verdicts[n].rule, verdicts[n].verdict, verdicts[n].evidence) == ("reconciled_by_status", "VERIFIED", "E4")
        for n in matched
    )
    if not mine:
        state = "not_attempted"
        why.add("no_matching_call")
    elif mine[-1].get("ambiguous"):  # no reply: it may have happened
        if not settled:
            state = "unknown"
            why.add("outcome_unknown")
    elif mine[-1].get("error") is not None:
        state = "rejected"
        why.add("call_rejected")
    elif mine[-1].get("pending") and not settled:
        state = "pending"
        why.add("call_pending")

    claim_id = receipt = None
    if not matched:
        why.add("claim_target_mismatch")
    for n in matched:
        # Another tool's call may have proved it: any tool's for a claim naming none, else one the daemon reads as
        # this tool. That is not proof of this one.
        others = provers - {intent.tool}
        if (claims[n].get("tool") is None and others) or any(_tool_key(o) == _tool_key(intent.tool) for o in others):
            why.add("claim_not_verified")
        v = verdicts[n] if n < len(verdicts) else None
        if v is None or v.verdict != "VERIFIED":
            why.add("claim_not_verified")
        if v is None:
            continue
        claim_id, receipt = v.claim_id, v.receipt
        if v.reason_code == "evidence_below_minimum" or v.evidence not in ("E3", "E4"):
            why.add("evidence_below_minimum")
        if v.identity != "exact":
            why.add("identity_not_exact")
        if v.reason_code == "pending_in_body":
            why.add("call_pending")
            state = state or "pending"
    return Item(intent, state or ("unknown" if why else "succeeded"), tuple(sorted(why)), claim_id, receipt)


async def _call(client: Client | AsyncClient, method: str, *args: Any, **kwargs: Any) -> Any:
    fn = getattr(client, method)
    if inspect.iscoroutinefunction(fn):
        return await fn(*args, **kwargs)
    return await asyncio.to_thread(fn, *args, **kwargs)


async def _receipts(client: Client | AsyncClient, result: WitnessResult | None) -> dict[str, Any]:
    """The `receipts` of `receipt_get` for the result's verdicts; what cannot be fetched is missing, which holds."""
    hashes = [] if result is None else [v.receipt for v in result.verdicts if v.receipt]
    found: dict[str, Any] = {}
    try:
        for n in range(0, len(hashes), _MAX_RECEIPTS):
            reply = await _call(client, "receipt_get", hashes[n : n + _MAX_RECEIPTS])
            found.update(reply.get("receipts") or {})
    except WithsayError as e:
        log.warning("withsay: %s; the answer is held", e)
    return found


async def _witness(
    client: Client | AsyncClient,
    decision: Decision,
    intents: Sequence[Intent],
    contracts: Mapping[str, Mapping[str, Any]],
    trace: Mapping[str, Any],
) -> WitnessResult:
    """Ask again about a decision's run: the same answer, session and, under `receipt_required`, operation."""
    recorded = decision.evidence == "receipt_required"
    context = {"evidence": decision.evidence, "operation": operation_of(intents)} if recorded else {}
    result: WitnessResult = await _call(
        client, "witness", text=decision.candidate, trace=dict(trace),
        tools=_daemon_contracts(contracts, await _call(client, "capabilities")), harness=HARNESS,
        session=decision.session, min_evidence=MIN_EVIDENCE, **context,
    )  # fmt: skip
    return result


def _held(decision: Decision, reasons: frozenset[str] | set[str], fallback: str) -> Decision:
    """`decision` with these run reasons added: a hold, whatever it was."""
    if not reasons:
        return decision
    return dataclasses.replace(decision, status="hold", reasons=tuple(sorted({*decision.reasons, *reasons})),
                               text=fallback, response_sha256=_sha256(fallback))  # fmt: skip


async def reconcile_evidence(
    client: Client | AsyncClient,
    decision: Decision,
    *,
    intents: Sequence[Intent],
    contracts: Mapping[str, Mapping[str, Any]],
    render: Callable[[tuple[Item, ...]], str],
    fallback: str = FALLBACK,
) -> Decision:
    """After `recording_failed` (§21.2): send the kept trace again under the same operation and decide again. No tool
    or model runs. A decision that witnessed nothing is returned as it is; a daemon error is raised."""
    if decision.evidence != "receipt_required":
        raise ValueError('reconcile_evidence takes a decision made with evidence="receipt_required"')
    if decision.trace is None:
        return decision
    result = await _witness(client, decision, intents, contracts, decision.trace)
    again = decide(
        intents, contracts, decision.trace, result, render=render, fallback=fallback, candidate=decision.candidate,
        evidence=decision.evidence, receipts=await _receipts(client, result), started_at=decision.started_at,
        session=decision.session,
    )  # fmt: skip
    return _held(again, _STICKY & set(decision.reasons), fallback)


def _observed(n: int, status: Mapping[str, Any], intent: Intent, answer: str, seq: int) -> dict[str, Any]:
    """A status read as a trace call."""
    from .trace import clean  # trace.py imports `daemon_name` from here

    result, cut = clean(answer)
    return {"seq": seq, "tool": status["tool"], "args": {status["id_arg"]: intent.target}, "result": result,
            "error": None, "effect": None, "pending": False, "truncated": cut, "agent": None,
            "id": f"withsay-observe-{n}"}  # fmt: skip


async def resolve_pending(
    client: Client | AsyncClient,
    decision: Decision,
    *,
    intents: Sequence[Intent],
    contracts: Mapping[str, Mapping[str, Any]],
    render: Callable[[tuple[Item, ...]], str],
    observe: Callable[[Intent], Awaitable[str]],
    deadline_s: float,
    interval_s: float = 1.0,
    fallback: str = FALLBACK,
) -> Decision:
    """Settle `pending` and `unknown` items by reading (§21.3): `observe(intent)` returns what the contract's
    `status.tool` would say about the target. It must only read; no tool or model runs here. The answer is asked of
    the daemon again until it delivers (E4) or `deadline_s` passes, then it is `pending` with `deadline_exceeded`. A
    decision that a status cannot change (nothing open, or a refusal) is returned as it is. The operation store is
    not updated: its operation stays in flight."""
    check_intents(intents, contracts)
    open_items = [i.intent for i in decision.items if i.state in ("pending", "unknown")]
    if decision.trace is None or not open_items or _STICKY & set(decision.reasons):
        return decision
    if unread := [i.tool for i in open_items if not contracts[i.tool].get("status")]:
        raise ValueError(f"resolve_pending needs a status contract for {unread[0]!r}")
    if "status_contract" not in await _call(client, "capabilities"):
        return _held(decision, {"capability_missing"}, fallback)

    calls = list(decision.trace.get("calls") or [])
    seq = 1 + max((c.get("seq", 0) for c in calls), default=0)
    seen: dict[int, dict[str, Any]] = {}  # the latest read of each open item: an unchanged answer is the same trace
    loop = asyncio.get_running_loop()
    end = loop.time() + deadline_s
    current = decision
    while True:
        for n, intent in enumerate(open_items):
            try:
                answer = await asyncio.wait_for(observe(intent), max(end - loop.time(), 0.001))
            except Exception as e:  # the host's read: no answer is no information
                log.warning("withsay: observe of %s failed: %r", intent.tool, e)
                continue
            seen[n] = _observed(n, contracts[intent.tool]["status"], intent, answer, seq + n)
        if seen:
            trace = {**decision.trace, "calls": [*calls, *(seen[n] for n in sorted(seen))]}
            try:
                result = await _witness(client, decision, intents, contracts, trace)
                current = decide(
                    intents, contracts, trace, result, render=render, fallback=fallback, candidate=decision.candidate,
                    evidence=decision.evidence, receipts=await _receipts(client, result)
                    if decision.evidence == "receipt_required" else None,
                    started_at=decision.started_at, session=decision.session,
                )  # fmt: skip
                if current.status == "deliver":
                    return current
            except WithsayError as e:
                log.warning("withsay: %s; still pending", e)
        if loop.time() >= end:
            break
        await asyncio.sleep(min(interval_s, max(end - loop.time(), 0)))
    reasons = tuple(sorted({*current.reasons, "deadline_exceeded"}))
    return dataclasses.replace(current, status="pending", reasons=reasons, text=fallback,
                               response_sha256=_sha256(fallback))  # fmt: skip


async def ack_delivery(
    client: Client | AsyncClient, decision: Decision, *, sink: str, delivered_sha256: str,
    outcome: Literal["delivered", "failed"],
) -> Mapping[str, Any]:  # fmt: skip
    """Sign what happened to `decision.text` (§21.3). A `delivered_sha256` that is not the decision's is recorded as
    `mismatch` and raised. `ValueError` for a decision made without `receipt_required`: nothing names its operation."""
    if decision.evidence != "receipt_required":
        raise ValueError('ack_delivery takes a decision made with evidence="receipt_required"')
    if outcome not in ("delivered", "failed"):
        raise ValueError('outcome must be "delivered" or "failed"')
    mismatch = delivered_sha256 != decision.response_sha256
    reply: Mapping[str, Any] = await _call(
        client, "delivery_ack", operation_of([i.intent for i in decision.items]), delivered_sha256, sink,
        "mismatch" if mismatch else outcome,
    )  # fmt: skip
    if mismatch:
        raise ValueError("mismatch: the delivered text is not the decision's; it was recorded as such")
    return reply


__all__ = [
    "FALLBACK",
    "MIN_EVIDENCE",
    "POLICY",
    "POLICY_2",
    "Decision",
    "FileOperations",
    "Intent",
    "Item",
    "MemoryOperations",
    "OperationStore",
    "ack_delivery",
    "check_intents",
    "daemon_name",
    "decide",
    "operation_of",
    "reconcile_evidence",
    "resolve_pending",
]
