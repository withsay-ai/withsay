"""T10 (helpers offline, wire equals §19.2 key for key) and T15 (no pass in the public surface)."""

from __future__ import annotations

import base64
import datetime
import json
import re
import subprocess
import sys
import time
from pathlib import Path
from typing import TYPE_CHECKING, Any

import pytest

import withsay.revocation as rev
from withsay import AsyncClient, Client, WithsayError, WithsayUnavailable
from withsay.revocation import (
    NEVER_OBSERVED,
    Control,
    Result,
    Source,
    Withdrawal,
    acheck,
    check,
    resume_route,
    retrieval_route,
)
from withsay.testing import StubServer

if TYPE_CHECKING:
    from tests.revocation.conftest import FakeStore

NS = ("memories", "t-001")
VERSION = "pricing-agreement@sha256:" + "ab" * 32
EXPECTED_NEVER = [
    "direct store reads that bypass the tested route",
    "vector similarity over embeddings of the withdrawn text",
    "paraphrased or summarised derivatives without a version tag",
    "caches, including prompt caches",
    "logs, traces and transcripts",
    "backups and snapshots not supplied",
    "fine-tuned or trained model weights",
    "other tenants, stores and namespaces",
    "delayed jobs and exports",
]
RESULT: dict[str, Any] = {
    "status": "leak", "statement": "the withdrawn source was found on a tested route", "version": VERSION,
    "withdrawal_sha256": "00" * 32,
    "routes": [{
        "kind": "retrieval", "name": "store:memories/t-001", "rule": "leak_marker", "verdict": "CONTRADICTED",
        "reason": "marker found on the tested route store:memories/t-001: 1 of 14 items", "claim_id": "C1",
        "receipt": "sha256:" + "11" * 32, "index": 7, "hits": [{"item": "m1", "marker": 0, "by": "marker"}],
        "control": {"rule": "control_found", "verdict": "VERIFIED", "reason": "r", "claim_id": "C2",
                    "receipt": "sha256:" + "22" * 32, "index": 8},
    }],
    "unobserved": ["vector-index:quotes"], "never_observed": EXPECTED_NEVER,
}  # fmt: skip


def _route(store: FakeStore, queries: list[str], *, limit: int = 10, **kw: Any) -> dict[str, Any]:
    return retrieval_route(
        "store:memories/t-001", lambda q: store.search(NS, query=q, limit=limit), queries,
        id=lambda it: it.key, text=lambda it: it.value.get("text"), version=lambda it: it.value.get("v"), **kw,
    )  # fmt: skip


def test_retrieval_route_orders_and_keeps_everything(store: FakeStore) -> None:
    store.seed(NS, "a", {"text": "alpha", "v": VERSION})
    store.seed(NS, "b", {"text": None})
    store.seed(NS, "d", {"text": "delta"})
    route = _route(store, ["q1", "q2"])
    assert [c["query"] for c in store.calls] == ["q1", "q2"]
    assert route == {
        "kind": "retrieval", "name": "store:memories/t-001", "queries": ["q1", "q2"], "complete": False,
        "items": [{"id": "a", "text": "alpha", "source_version": VERSION}, {"id": "b", "text": ""},
                  {"id": "d", "text": "delta"}],
    }  # fmt: skip


def test_four_results_one_id_none_is_dropped() -> None:
    """B3 repro: a repeated id with other text, a dict text and a bytes text are never dropped silently."""
    marker = "15% loyalty discount for Globex"
    results = [("d1", "clean intro"), ("d1", marker), ("d2", {"k": marker}), ("d3", marker.encode())]
    with pytest.raises(TypeError):
        retrieval_route("r", lambda _q: results, ["q"], id=lambda r: r[0], text=lambda r: r[1], complete=True)
    ok = retrieval_route("r", lambda _q: results[:2], ["q"], id=lambda r: r[0], text=lambda r: r[1], complete=True)
    assert [(i["id"], i["text"]) for i in ok["items"]] == [("d1", "clean intro"), ("d1", marker)]
    assert ok["complete"] is True


@pytest.mark.parametrize("bad", [{"k": "v"}, b"bytes", 7, ["x"]])
def test_text_that_is_not_a_str_or_none_raises(bad: Any) -> None:
    with pytest.raises(TypeError):
        retrieval_route("r", lambda _q: [("x", bad)], ["q"], id=lambda r: r[0], text=lambda r: r[1])


def test_exact_duplicate_dropped_same_id_other_tag_kept() -> None:
    rows = [("x", "one", None), ("x", "one", None), ("x", "one", VERSION), ("x", "one", VERSION), ("x", "two", None)]
    route = retrieval_route(
        "r", lambda _q: rows, ["q1", "q2"], id=lambda r: r[0], text=lambda r: r[1], version=lambda r: r[2]
    )
    assert route["items"] == [
        {"id": "x", "text": "one"}, {"id": "x", "text": "one", "source_version": VERSION}, {"id": "x", "text": "two"},
    ]  # fmt: skip


def test_non_string_version_tag_raises() -> None:
    with pytest.raises(TypeError):
        retrieval_route("r", lambda _q: [("x", "t", 5)], ["q"], id=lambda r: r[0], text=lambda r: r[1],
                        version=lambda r: r[2])  # fmt: skip


def test_helper_never_sets_complete(store: FakeStore) -> None:
    store.seed(NS, "a", {"text": "alpha"})
    assert _route(store, ["q"])["complete"] is False
    assert _route(store, ["q"], complete=True)["complete"] is True  # sent as the caller gave it
    assert _route(store, [])["items"] == []


def test_default_limit_misses_marker_at_position_23(store: FakeStore) -> None:
    for i in range(30):
        store.seed(NS, f"m{i}", {"text": "PA-2026-0042 applies" if i == 23 else f"note {i}"})
    route = _route(store, ["Globex discount"])  # the default limit of 10: the helper cannot widen it
    assert store.calls[0]["limit"] == 10 and len(route["items"]) == 10
    assert not any("PA-2026-0042" in i["text"] for i in route["items"])
    assert route["complete"] is False  # the flag exists for this case
    wide = _route(store, ["Globex discount"], limit=100, complete=True)
    assert any("PA-2026-0042" in i["text"] for i in wide["items"])


def _decoded(r: dict[str, Any]) -> bytes:
    assert r["kind"] == "resume" and r["name"] == "checkpoint:thread-42"
    assert set(r) == {"kind", "name", "checkpoint_b64"}
    return base64.b64decode(r["checkpoint_b64"], validate=True)


def test_resume_route_bytes_str_and_json() -> None:
    assert _decoded(resume_route("checkpoint:thread-42", b"\xff\x00raw")) == b"\xff\x00raw"
    assert _decoded(resume_route("checkpoint:thread-42", "naïve ☃")) == "naïve ☃".encode()
    assert (
        _decoded(resume_route("checkpoint:thread-42", {"k": "naïve", "n": [1, 2]}))
        == b'{"k": "na\xc3\xafve", "n": [1, 2]}'
    )
    assert _decoded(resume_route("checkpoint:thread-42", [1, "é"])) == '[1, "é"]'.encode()


def test_resume_route_refuses_what_json_cannot_hold() -> None:
    with pytest.raises(TypeError):
        resume_route("c", {"when": datetime.datetime(2026, 12, 1)})


@pytest.mark.parametrize("bad", [float("nan"), float("inf"), float("-inf")])
def test_resume_route_refuses_nan_and_infinity(bad: float) -> None:
    with pytest.raises(TypeError):
        resume_route("c", {"n": [1, bad]})


def _withdrawal(**kw: Any) -> Withdrawal:
    base: dict[str, Any] = {
        "source": Source("pricing-agreement", text="Globex gets a 15% loyalty discount."),
        "markers": ["15% loyalty discount for Globex", "PA-2026-0042"], "tenant": "t-001",
        "effective": "2026-12-01T00:00:00Z", "purpose": "quotes", "by": "legal-ops",
    }  # fmt: skip
    return Withdrawal(**(base | kw))


ROUTES: list[dict[str, Any]] = [
    {"kind": "retrieval", "name": "store:memories/t-001", "queries": ["Globex discount"], "complete": True,
     "items": [{"id": "m1", "text": "x", "source_version": VERSION}]},
    {"kind": "resume", "name": "checkpoint:thread-42", "checkpoint_b64": "e30="},
]  # fmt: skip


def test_request_equals_section_19_2_key_for_key(stub: StubServer) -> None:
    stub.on("revocation_check", RESULT)
    control = Control(
        Source("shipping-terms", text="Orders ship within 5 business days."), ["ships within 5 business days"]
    )
    with Client(stub.endpoint) as c:
        check(c, _withdrawal(), ROUTES, control=control, unobserved=["vector-index:quotes", "nightly-export"],
              session="rev-2026-12-11")  # fmt: skip
    (req,) = stub.requests
    assert req["op"] == "revocation_check"
    assert req["params"] == {
        "withdrawal": {"source": {"id": "pricing-agreement", "text": "Globex gets a 15% loyalty discount."},
                       "markers": ["15% loyalty discount for Globex", "PA-2026-0042"], "tenant": "t-001",
                       "purpose": "quotes", "by": "legal-ops", "effective": "2026-12-01T00:00:00Z"},
        "control": {"source": {"id": "shipping-terms", "text": "Orders ship within 5 business days."},
                    "markers": ["ships within 5 business days"]},
        "routes": ROUTES,
        "unobserved": ["vector-index:quotes", "nightly-export"],
        "context": {"session": "rev-2026-12-11", "harness": "sdk"},
    }  # fmt: skip


def test_optional_members_are_omitted_not_null(stub: StubServer) -> None:
    stub.on("revocation_check", RESULT)
    w = _withdrawal(source=Source("pricing-agreement", sha256="ab" * 32), purpose=None, by=None)
    with Client(stub.endpoint) as c:
        check(c, w, ROUTES)
    assert stub.ops("revocation_check")[0] == {
        "withdrawal": {"source": {"id": "pricing-agreement", "sha256": "ab" * 32},
                       "markers": ["15% loyalty discount for Globex", "PA-2026-0042"], "tenant": "t-001",
                       "effective": "2026-12-01T00:00:00Z"},
        "routes": ROUTES, "unobserved": [], "context": {"harness": "sdk"},
    }  # fmt: skip


def test_result_is_a_report_not_a_boolean(stub: StubServer) -> None:
    stub.on("revocation_check", RESULT)
    with Client(stub.endpoint) as c:
        r = check(c, _withdrawal(), ROUTES)
    assert (r.status, r.version, r.unobserved) == ("leak", VERSION, ("vector-index:quotes",))
    assert r.withdrawal_sha256 == "00" * 32
    assert r.never_observed == NEVER_OBSERVED
    assert r.routes[0].rule == "leak_marker" and r.routes[0].verdict == "CONTRADICTED"
    assert r.routes[0].hits == ({"item": "m1", "marker": 0, "by": "marker"},)
    assert r.routes[0].control is not None and r.routes[0].control["verdict"] == "VERIFIED"
    assert r.raw == RESULT
    for name in ("ok", "passed", "clean"):
        assert not hasattr(r, name)
    assert not hasattr(Result, "__bool__") and not hasattr(Result, "__len__")
    assert list(NEVER_OBSERVED) == EXPECTED_NEVER


def _refuse(_p: dict[str, Any]) -> dict[str, Any]:
    raise WithsayError("invalid_state", "no key or ledger")


def _slow(_p: dict[str, Any]) -> dict[str, Any]:
    time.sleep(1.0)
    return RESULT


def test_check_reraises_daemon_error(stub: StubServer) -> None:
    stub.on("revocation_check", _refuse)
    with Client(stub.endpoint) as c, pytest.raises(WithsayError) as e:
        check(c, _withdrawal(), ROUTES)
    assert e.value.code == "invalid_state"


def test_check_reraises_timeout(stub: StubServer) -> None:
    stub.on("revocation_check", _slow)
    with Client(stub.endpoint, timeout=0.2) as c, pytest.raises(WithsayUnavailable):
        check(c, _withdrawal(), ROUTES)


def test_unknown_op_is_an_error_to_the_caller(stub: StubServer) -> None:
    stub.handlers.pop("revocation_check", None)  # as a daemon older than this round: unknown_op
    with Client(stub.endpoint) as c, pytest.raises(WithsayError):
        check(c, _withdrawal(), ROUTES)


async def test_acheck_same_request_same_result(stub: StubServer) -> None:
    stub.on("revocation_check", RESULT)
    control = Control(Source("shipping-terms", sha256="cd" * 32), ["ships within 5 business days"])
    c = AsyncClient(stub.endpoint)
    try:
        r = await acheck(c, _withdrawal(), ROUTES, control=control, unobserved=["u"], session="s")
    finally:
        await c.close()
    assert r.status == "leak" and r.routes[0].index == 7
    sent = stub.ops("revocation_check")[0]
    assert sent["control"] == {
        "source": {"id": "shipping-terms", "sha256": "cd" * 32},
        "markers": ["ships within 5 business days"],
    }
    assert sent["context"] == {"session": "s", "harness": "sdk"} and sent["unobserved"] == ["u"]


async def test_acheck_reraises_daemon_error(stub: StubServer) -> None:
    stub.on("revocation_check", _refuse)
    c = AsyncClient(stub.endpoint)
    try:
        with pytest.raises(WithsayError) as e:
            await acheck(c, _withdrawal(), ROUTES)
    finally:
        await c.close()
    assert e.value.code == "invalid_state"


async def test_acheck_reraises_timeout(stub: StubServer) -> None:
    stub.on("revocation_check", _slow)
    c = AsyncClient(stub.endpoint, timeout=0.2)
    try:
        with pytest.raises(WithsayUnavailable):
            await acheck(c, _withdrawal(), ROUTES)
    finally:
        await c.close()


def test_no_store_package_is_imported() -> None:
    src = str(Path(rev.__file__).resolve().parents[1])
    code = (
        f"import json, sys; sys.path.insert(0, {src!r}); import withsay.revocation; "
        "bad = [m for m in sys.modules if m.split('.')[0] in ('langgraph', 'mem0', 'graphiti_core') "
        "or m.startswith('psycopg')]; print(json.dumps(bad))"
    )
    out = subprocess.run([sys.executable, "-c", code], capture_output=True, text=True, check=True)
    assert json.loads(out.stdout) == []


FORBIDDEN = ("clean", "deleted", "erased", "purged", "removed", "compliant", "compliance", "safe", "gone", "passed")


def test_no_pass_in_the_public_surface() -> None:
    """T15: whole words, case ignored, anywhere in the module source (names, docstrings, fixed strings)."""
    source = Path(rev.__file__).read_text("utf-8")
    assert re.findall(r"\b(" + "|".join(FORBIDDEN) + r")\b", source, flags=re.IGNORECASE) == []
    public = [n for n in dir(rev) if not n.startswith("_")]
    assert [n for n in public if re.search("|".join(FORBIDDEN), n, flags=re.IGNORECASE)] == []
