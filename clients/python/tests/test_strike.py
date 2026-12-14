"""Test 42 (frameworks.md §15.8): the shared strike core, against `spec/conformance/strike/marker.json` and a real
`withsay serve`."""

from __future__ import annotations

import hashlib
import json
from collections.abc import Callable
from dataclasses import dataclass
from pathlib import Path
from typing import Any

import pytest

import withsay._strike as core
import withsay.mem0
from tests.mem0.conftest import SESSION, client, daemon, erratum  # noqa: F401  (fixtures)
from withsay import Client, Erratum, WithsayError, WithsayIncomplete, WithsayUnavailable
from withsay.testing import StubServer, capture_warnings, find_conformance
from withsay.unlearn import Original, Pending

SPEC = find_conformance(Path(__file__).parent)
assert SPEC is not None, "spec/conformance not found"
CASES: list[dict[str, Any]] = json.loads((SPEC / "strike" / "marker.json").read_text("utf-8"))


def test_mem0_reexports_the_shared_core() -> None:
    assert withsay.mem0.WithsayStruck is core.WithsayStruck
    assert withsay.mem0.META_ORIGINAL is core.META_ORIGINAL


@pytest.mark.parametrize("case", CASES, ids=[c["name"] for c in CASES])
def test_marker_conformance(case: dict[str, Any]) -> None:
    assert core.struck_text(case["text"], Erratum.from_dict(case["erratum"])) == case["struck"]


def test_struck_text_no_longer_reasserts(client: Client, erratum: Erratum) -> None:  # noqa: F811
    assert client.reasserts(erratum.excerpt, SESSION) is not None
    for text in (erratum.excerpt, f"Note.\n{erratum.excerpt}\r\nEnd.", erratum.excerpt + chr(0x2028) + "done"):
        assert client.reasserts(core.struck_text(text, erratum), SESSION) is None


def test_intact_and_meta(erratum: Erratum) -> None:  # noqa: F811
    text = core.struck_text("I refunded order A-17.", erratum)
    meta = core.struck_meta({"source": "chat", core.META_STRUCK: False}, "I refunded order A-17.", erratum)
    assert meta == {
        "source": "chat",
        core.META_STRUCK: True,
        core.META_ERRATUM: erratum.erratum_id,
        core.META_RECEIPT: erratum.receipt,
        core.META_ORIGINAL: "I refunded order A-17.",
        core.META_DIGEST: "sha256:" + hashlib.sha256(text.encode()).hexdigest(),
        core.META_CORRECTIONS: [{"erratum_id": erratum.erratum_id, "receipt": erratum.receipt}],
    }
    assert core.intact(text, meta)
    assert not core.intact("edited since. " + text, meta)
    assert not core.intact(text, {**meta, core.META_STRUCK: "true"})  # the flag must be the bool True
    assert not core.intact(text + "\nUSER ADDED: phone 555", meta)  # an appended line is a change, not the marker
    assert not core.intact(f"{text}\nI refunded order A-17.", meta)
    assert not core.intact(text.replace("A-17", "A-18"), meta)
    assert not core.intact(text, {**meta, core.META_DIGEST: ["not", "a", "str"]})
    # the digest is not the whole check: the stored original and id must still be the ones the marker lines carry
    assert not core.intact(text, {**meta, core.META_ORIGINAL: "Something else."})
    assert not core.intact(text, {**meta, core.META_ERRATUM: "01OTHER"})
    assert not core.intact(text, {**meta, core.META_ERRATUM: ["not", "a", "str"]})
    multi = "a\r\nb\u2028c"
    assert core.intact(core.struck_text(multi, erratum), core.struck_meta({}, multi, erratum))
    restored = core.restored_meta(meta)
    assert restored == {**meta, core.META_STRUCK: False, core.META_ORIGINAL: ""}
    assert not core.intact(text, restored)


def test_intact_without_a_digest_is_the_earlier_check(erratum: Erratum) -> None:  # noqa: F811
    """An item an older client wrote: the marker lines of the stored original, then one erratum line."""
    text = core.struck_text("I refunded order A-17.", erratum)
    meta = {k: v for k, v in core.struck_meta({}, "I refunded order A-17.", erratum).items() if k != core.META_DIGEST}
    assert core.intact(text, meta)
    assert not core.intact(text, {**meta, core.META_ERRATUM: "01OTHER"})
    assert not core.intact(text, {**meta, core.META_ORIGINAL: "Something else."})
    assert not core.intact(text, {**meta, core.META_ERRATUM: ["not", "a", "str"]})
    assert not core.intact(text + "\nUSER ADDED: phone 555", meta)


def test_refuse(client: Client, erratum: Erratum, tmp_path: Path) -> None:  # noqa: F811
    with pytest.raises(core.WithsayStruck) as hit:
        core.refuse(client, ["unrelated", f"Done: {erratum.excerpt}"], SESSION, strict=False)
    assert hit.value.erratum == erratum and hit.value.code == "struck" and str(hit.value) == f"struck: {erratum.text}"
    core.refuse(client, ["unrelated", core.struck_text(erratum.excerpt, erratum)], SESSION, strict=False)
    core.refuse(client, [erratum.excerpt], "another-session", strict=False)

    down = Client(tmp_path / "absent" / "serve.json")
    with capture_warnings() as warnings:
        core.refuse(down, ["a"], None, strict=False)
        core.refuse(down, ["b"], None, strict=False)
    assert len(warnings) == 1 and "answers are not being checked" in warnings[0]
    with pytest.raises(WithsayUnavailable):
        core.refuse(down, ["a"], None, strict=True)


# -- spec/conformance/clients: strike.json, restore.json, recheck.json, scan.json. The `check_*` functions run
# -- against both connectors (tests/mem0/test_shared_fixtures.py, tests/langgraph_store/test_shared_fixtures.py).

CLIENTS = SPEC / "clients"


def fixture(name: str) -> Any:
    return json.loads((CLIENTS / f"{name}.json").read_text("utf-8"))


STRIKE, RESTORE, RECHECK, SCAN, PROFILE = (fixture(n) for n in ("strike", "restore", "recheck", "scan", "profile"))
RENDER = {r["id"]: r for r in STRIKE["render"]}


def ids_of(rows: list[dict[str, Any]]) -> list[str]:
    return [r["id"] for r in rows]


def _errata(rows: list[dict[str, Any]]) -> list[Erratum]:
    return [Erratum.from_dict(e) for e in rows]


@pytest.mark.parametrize("case", STRIKE["render"], ids=ids_of(STRIKE["render"]))
def test_render_fixture(case: dict[str, Any]) -> None:
    es = _errata(case["errata"])
    assert core.struck_text(case["original"], es) == case["expect"]["text"]
    assert core.struck_meta(case["metadata"], case["original"], es) == case["expect"]["metadata"]


@pytest.mark.parametrize("case", STRIKE["edits"], ids=ids_of(STRIKE["edits"]))
def test_edits_fixture(case: dict[str, Any]) -> None:
    assert core.intact(case["text"], RENDER[case["base"]]["expect"]["metadata"]) is case["expect"]["intact"]


@dataclass
class Harness:
    """One connector over one fake store and a stub daemon, as the shared checks see it."""

    stub: StubServer
    make: Callable[..., Any]  # (**kwargs) -> a connector over the stub
    seed: Callable[[str, dict[str, Any]], str]  # text, metadata -> item id
    read: Callable[[str], tuple[str, dict[str, Any]]]  # id -> text, metadata
    locator: Callable[[str], str]
    original: Callable[[str, dict[str, Any]], Original]
    writes: Callable[[], int]  # store writes so far (update, add, put)
    add: Callable[[Any, str], Any]  # connector, text: the guarded write
    route_rows: Callable[[list[dict[str, Any]]], Callable[[str], list[Any]]]  # rows -> a `search=`
    drops_keys: bool  # False: the store cannot drop a metadata key (Mem0 OSS `update` merges)


def _plant(h: Harness, errata: list[dict[str, Any]], excerpt: str = "refunded") -> None:
    """The ledger holds these errata, each matching the text of the base item."""
    h.stub.errata.extend({**e, "excerpt": excerpt, "session": None} for e in errata)


def check_strike_writes_the_fixture(h: Harness, case: dict[str, Any]) -> None:
    _plant(h, case["errata"], case["original"].split()[0])
    item = h.seed(case["original"], case["metadata"])
    report = h.make().strike(apply=True)
    assert [c.applied for c in report.changes] == [True]
    assert h.read(item) == (case["expect"]["text"], case["expect"]["metadata"])
    assert report.changes[0].erratum_id == min(e["erratum_id"] for e in case["errata"])


def check_withdraw(h: Harness, case: dict[str, Any]) -> None:
    base = RENDER[case["base"]]
    _plant(h, base["errata"])
    item = h.seed(base["expect"]["text"], base["expect"]["metadata"])
    for step in case["steps"]:
        h.stub.withdraw(step["withdraw"])
        report = h.make().undo()
        assert [c.applied for c in report.changes] == [True], step
        want = step["expect"]
        assert h.read(item) == (want["text"], want["metadata"]), step
        assert core.intact(want["text"], want["metadata"]) is (want["state"] == "re-rendered")


def check_undo_one_correction(h: Harness) -> None:
    """`undo(erratum_id)` takes back that correction and nothing else, while the others still apply."""
    base = RENDER["three"]
    _plant(h, base["errata"])
    item = h.seed(base["expect"]["text"], base["expect"]["metadata"])
    assert [c.applied for c in h.make().undo("E-0002").changes] == [True]
    text, meta = h.read(item)
    assert text.splitlines()[0].startswith("STRUCK E-0001: ") and "E-0002" not in text
    assert [c["erratum_id"] for c in meta[core.META_CORRECTIONS]] == ["E-0001", "E-0003"]
    assert core.intact(text, meta)


def check_legacy(h: Harness, case: dict[str, Any]) -> None:
    if case["named"] is None:
        h.stub.capabilities.remove("errata_named")
    _plant(h, case["named"] or [])
    item = h.seed(case["item"]["text"], case["item"]["metadata"])
    before = h.read(item)
    change = h.make().undo("E-0001").changes[0]
    want = case["expect"]
    assert (change.applied, change.skipped) == ((True, None) if want["outcome"] == "undone" else (False, "changed"))
    assert (h.read(item) != before) is want["written"]
    assert change.note == want.get("note")


def check_daemon_without_all_corrections(h: Harness) -> None:
    """A daemon that sends one correction: behaviour as before, and the report says so."""
    h.stub.capabilities.remove("reasserts_all")
    _plant(h, RENDER["two-given-out-of-id-order"]["errata"])
    item = h.seed("I refunded order A-17.", {})
    change = h.make().strike(apply=True).changes[0]
    assert change.note == core.ONE_NOTE
    assert h.read(item)[1][core.META_CORRECTIONS] == [{"erratum_id": "E-0001", "receipt": change.receipt}]


def check_older_daemon_undo(h: Harness) -> None:
    """Without `reasserts_all` the daemon cannot say which other corrections apply: undo restores, as before."""
    h.stub.capabilities.remove("reasserts_all")
    one = RENDER["one"]
    _plant(h, one["errata"])
    item = h.seed(one["expect"]["text"], one["expect"]["metadata"])
    h.stub.withdraw("E-0001")
    _plant(
        h, [e for e in RENDER["two-given-out-of-id-order"]["errata"] if e["erratum_id"] == "E-0002"]
    )  # E-0002 is active and matches the original
    change = h.make().undo().changes[0]
    assert (change.applied, h.read(item)[0], change.note) == (True, one["original"], core.ONE_NOTE)


def check_restore(h: Harness, case: dict[str, Any]) -> None:
    item = h.seed(case["now"]["text"], case["now"]["metadata"])
    before, writes = h.read(item), h.writes()
    pending = Pending(1, "store:x", h.locator(item), "placeholder", placeholder=case["action"]["placeholder"])
    out = h.make().restore(pending, h.original(case["original"]["text"], case["original"]["metadata"]))
    want = case["expect"]
    assert out.state == want["state"]
    if not want["written"]:
        assert h.read(item) == before and h.writes() == writes
        assert want["why_contains"] in (out.why or "")
        return
    text, meta = h.read(item)
    assert text == want["text"]
    assert {k: v for k, v in meta.items() if h.drops_keys or k != core.META_WITHHELD} == want["metadata"]
    if want["kept_keys"]:
        assert want["why_contains"] in (out.why or "")
    else:
        assert "kept metadata" not in (out.why or "")


def check_recheck(h: Harness, case: dict[str, Any]) -> None:
    conn = h.make(search=h.route_rows(case["rows"]))
    if case["expect"].get("raises"):
        with pytest.raises(TypeError):
            conn.reprobe(case["queries"])
        return
    items = conn.reprobe(case["queries"])["items"]
    assert items == [{**i, "id": h.locator(i["id"])} for i in case["expect"]["items"]]


def check_scan_write(h: Harness, case: dict[str, Any], mode: str) -> None:
    reply = case["reply"]
    if "error" in reply:
        err = WithsayError(reply["error"]["code"], reply["error"]["message"])
        h.stub.on("unlearn_scan", lambda _p: (_ for _ in ()).throw(err))
    else:
        h.stub.on("unlearn_scan", {"generation": 0, **reply})  # every daemon with the op sends it (§20.1)
    conn, writes = h.make(on_incomplete=mode), h.writes()
    if case["write"][mode] == "allowed":
        h.add(conn, "a fact")
        assert h.writes() == writes + 1
        return
    with pytest.raises(core.WithsayStruck if reply.get("hits") else WithsayIncomplete) as stop:
        h.add(conn, "a fact")
    assert h.writes() == writes
    if not reply.get("hits"):
        assert isinstance(stop.value, WithsayIncomplete) and stop.value.code == "incomplete_check" and stop.value.why


def check_profile_write(h: Harness, case: dict[str, Any]) -> None:
    """`profile.json`: a cut scan, the daemon's `health`, and the caller's `on_incomplete` (or none). `health` is read
    once per connection, and not at all when the caller gave the argument."""
    health = case["health"]
    if "error" in health:
        err = WithsayError(health["error"]["code"], health["error"]["message"])
        h.stub.on("health", lambda _p: (_ for _ in ()).throw(err))
    else:
        h.stub.on("health", health)
    h.stub.on("unlearn_scan", {"hits": [], "truncated": True, "generation": 0})
    conn, writes = h.make(**({} if case["argument"] is None else {"on_incomplete": case["argument"]})), h.writes()
    for n in (1, 2):
        if case["expect"]["write"] == "allowed":
            h.add(conn, "a fact")
        else:
            with pytest.raises(WithsayIncomplete):
                h.add(conn, "a fact")
        assert h.writes() == writes + (n if case["expect"]["write"] == "allowed" else 0)
    asked = sum(r["op"] == "health" for r in h.stub.requests)
    # An error reply is not kept, so it is asked again; any other reply is kept for the connection.
    assert asked == (0 if case["argument"] else 2 if "error" in health else 1)


def check_strict_truncated_scan(h: Harness) -> None:
    """The reviewer's strict write: a scan the daemon cut. Under `stop` the store is not called; by default it is."""
    h.stub.on("unlearn_scan", {"hits": [], "truncated": True})
    writes = h.writes()
    h.add(h.make(strict=True), "a fact")
    assert h.writes() == writes + 1
    with pytest.raises(WithsayIncomplete):
        h.add(h.make(strict=True, on_incomplete="stop"), "a fact")
    assert h.writes() == writes + 1
    with pytest.raises(ValueError):
        h.make(on_incomplete="wait")


def test_route_version_sends_no_tag_for_a_held_placeholder() -> None:
    """A placeholder keeps the `source_version` it had; sending it would make the daemon match the placeholder as a
    copy of the source."""
    tag = "profile@sha256:" + "a" * 64
    assert core.route_version({core.META_VERSION: tag}) == tag
    assert core.route_version({core.META_VERSION: tag, core.META_WITHHELD: "W-0001#1"}) is None
    assert core.route_version(None) is None


# -- §20.1: source versions in `refuse` ------------------------------------------------------------------------------

VERSION_HIT = {"hits": [], "version_hits": [{"version": 0, "id": "W-0042"}], "generation": 7, "reply": "refused"}
CLEAN = {"hits": [], "generation": 7}


@pytest.mark.parametrize(
    ("meta", "expected"),
    [
        ({}, ((), False)),
        ({"other": 1}, ((), False)),
        (None, ((), False)),  # not a mapping: a LangGraph `put(value=None)` is a delete
        ({"source_version": "doc@v1"}, (("doc@v1",), False)),
        ({"source_version": ""}, ((), True)),
        ({"source_version": 7}, ((), True)),
        ({"source_version": None}, ((), True)),
        ({"source_version": ["doc@v1"]}, ((), True)),
    ],
)
def test_versions_of(meta: Any, expected: tuple[tuple[str, ...], bool]) -> None:
    assert core.versions_of(meta) == expected


def test_a_version_is_sent_with_the_capability_and_its_hit_is_refused_even_with_no_text() -> None:
    with StubServer() as stub, Client(stub.endpoint) as c:
        stub.on("unlearn_scan", VERSION_HIT)
        with pytest.raises(core.WithsayStruck) as hit:
            core.refuse(c, [], "s1", strict=False, versions=("doc@v1",))
        assert hit.value.withheld_id == "W-0042"
        assert stub.ops("unlearn_scan") == [
            {"texts": [], "session": "s1", "record": True, "site": "write_back", "versions": ["doc@v1"]}
        ]


def test_refuse_returns_the_generation_and_asks_nothing_new_when_there_is_no_version() -> None:
    with StubServer() as stub, Client(stub.endpoint) as c:
        stub.on("unlearn_scan", CLEAN)
        assert core.refuse(c, ["a"], None, strict=False, on_incomplete="stop") == 7
        assert stub.ops("health") == []  # capabilities are read only for a write that carries a version
        assert core.refuse(c, [], None, strict=False, on_incomplete="stop") is None
        assert len(stub.ops("unlearn_scan")) == 1


@pytest.mark.parametrize("texts", [["a"], []])
def test_an_old_daemon_is_sent_no_version_and_only_stop_holds_the_write(texts: list[str]) -> None:
    with StubServer() as stub, Client(stub.endpoint) as c:
        stub.capabilities.remove("version_guard")
        assert core.refuse(c, texts, None, strict=True, on_incomplete="proceed", versions=("doc@v1",)) == 0
        with pytest.raises(WithsayIncomplete, match="the daemon cannot check source versions"):
            core.refuse(c, texts, None, strict=False, on_incomplete="stop", versions=("doc@v1",))
        assert all("versions" not in p for p in stub.ops("unlearn_scan"))


def test_a_malformed_version_holds_the_write_only_under_stop() -> None:
    with StubServer() as stub, Client(stub.endpoint) as c:
        core.refuse(c, ["a"], None, strict=True, on_incomplete="proceed", malformed_version=True)
        with pytest.raises(WithsayIncomplete, match="source_version is not a string"):
            core.refuse(c, ["a"], None, strict=False, on_incomplete="stop", malformed_version=True)
        with pytest.raises(WithsayIncomplete, match="source_version is not a string"):
            core.refuse(c, [], None, strict=False, on_incomplete="stop", malformed_version=True)


def _like_the_daemon(reply: dict[str, Any]) -> Callable[[dict[str, Any]], dict[str, Any]]:
    """`reply`, after the daemon's §20.1 bounds on `params.versions`."""

    def handler(p: dict[str, Any]) -> dict[str, Any]:
        versions = p.get("versions", [])
        if len(versions) > 64 or any(not 1 <= len(v.encode()) <= 4096 for v in versions):
            raise WithsayError("bad_request", "params.versions: at most 64 strings of 1 to 4096 bytes")
        return reply

    return handler


@pytest.mark.parametrize(
    ("versions", "sent"),
    [
        (("é" * 2049,), None),  # 4098 bytes
        (("",), None),
        (("é" * 2049, "doc@v1"), ["doc@v1"]),
        (tuple(f"doc@v{i}" for i in range(65)), [f"doc@v{i}" for i in range(64)]),
    ],
    ids=["4098-bytes", "empty", "one-of-two", "65-versions"],
)
def test_a_version_the_daemon_would_reject_does_not_cost_the_text_check(
    versions: tuple[str, ...], sent: list[str] | None
) -> None:
    """The daemon answers `bad_request` for the whole scan, which would fail open and skip the literal check."""
    hit = {"hits": [{"text": 0, "id": "W-0042", "marker": 0, "range": [0, 1]}]}
    with StubServer() as stub, Client(stub.endpoint) as c:
        stub.on("unlearn_scan", _like_the_daemon(hit))
        with pytest.raises(core.WithsayStruck):
            core.refuse(c, ["repeats the memo"], None, strict=False, on_incomplete="proceed", versions=versions)
        stub.on("unlearn_scan", _like_the_daemon(CLEAN))
        core.refuse(c, ["a"], None, strict=True, on_incomplete="proceed", versions=versions)
        with pytest.raises(WithsayIncomplete, match="source_version not sent"):
            core.refuse(c, ["a"], None, strict=False, on_incomplete="stop", versions=versions)
        assert [p.get("versions") for p in stub.ops("unlearn_scan")] == [sent] * 3


def test_a_versioned_write_with_the_daemon_down(tmp_path: Path) -> None:
    down = Client(tmp_path / "serve.json")
    core.refuse(down, [], None, strict=False, versions=("doc@v1",))  # default: fails open
    with pytest.raises(WithsayUnavailable):
        core.refuse(down, [], None, strict=True, versions=("doc@v1",))
    with pytest.raises(WithsayIncomplete, match="check did not run"):
        core.refuse(down, [], None, strict=False, on_incomplete="stop", versions=("doc@v1",))
