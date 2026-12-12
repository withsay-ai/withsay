"""spec/conformance/clients/{scan,witness}.json: the two clients must decode and decide these rows the same way.
The `write` column of scan.json belongs to the connectors (WP6)."""

from __future__ import annotations

import json
from pathlib import Path
from typing import Any

import pytest

from withsay import AsyncClient, Client, WithsayError, WitnessResult
from withsay._proto import Hit
from withsay.testing import StubServer

DIR = Path(__file__).resolve().parents[3] / "spec" / "conformance" / "clients"
SCAN = json.loads((DIR / "scan.json").read_text("utf-8"))
WITNESS = json.loads((DIR / "witness.json").read_text("utf-8"))
DELIVERY = json.loads((DIR / "delivery.json").read_text("utf-8"))


def _script(stub: StubServer, reply: dict[str, Any]) -> None:
    def handler(_p: dict[str, Any]) -> dict[str, Any]:
        if "error" in reply:
            raise WithsayError(reply["error"]["code"], reply["error"]["message"])
        return reply

    stub.on("unlearn_scan", handler)


@pytest.mark.parametrize("row", SCAN, ids=[r["id"] for r in SCAN])
def test_scan_detailed_decodes(row: dict[str, Any]) -> None:
    with StubServer() as stub, Client(stub.endpoint) as c:
        _script(stub, row["reply"])
        want = row["expect"]
        if "error" in want:
            with pytest.raises(WithsayError) as e:
                c.scan_detailed(["a text"])
            assert e.value.code == want["error"]
            return
        r = c.scan_detailed(["a text"])
        assert r.hits == tuple(Hit.from_dict(h) for h in want["hits"])
        assert (r.complete, r.truncated, r.warnings) == (want["complete"], want["truncated"], tuple(want["warnings"]))
        assert r.reply == row["reply"]  # held as received


@pytest.mark.parametrize("row", SCAN, ids=[r["id"] for r in SCAN])
async def test_async_scan_detailed_decodes(row: dict[str, Any]) -> None:
    with StubServer() as stub:
        _script(stub, row["reply"])
        c = AsyncClient(stub.endpoint)
        want = row["expect"]
        if "error" in want:
            with pytest.raises(WithsayError) as e:
                await c.scan_detailed(["a text"])
            assert e.value.code == want["error"]
        else:
            r = await c.scan_detailed(["a text"])
            assert (r.complete, r.truncated, r.warnings) == (
                want["complete"],
                want["truncated"],
                tuple(want["warnings"]),
            )
        await c.close()


def test_scan_stays_hits_only_and_truncated_differs_from_complete() -> None:
    hit = {"text": 0, "id": "W-0042", "marker": 0, "range": [2, 14]}
    with StubServer() as stub, Client(stub.endpoint) as c:
        stub.on("unlearn_scan", [{"hits": [hit]}, {"hits": [hit], "truncated": True, "warnings": ["w"]}])
        full, cut = c.scan_detailed(["x"]), c.scan_detailed(["x"])
        assert full.complete and not cut.complete
        stub.on("unlearn_scan", {"hits": [hit], "truncated": True})
        assert c.scan(["x"]) == (Hit(0, "W-0042", 0, (2, 14)),)  # a tuple of hits, nothing more
        assert stub.ops("unlearn_scan")[0] == stub.ops("unlearn_scan")[1]  # the same request


@pytest.mark.parametrize("row", WITNESS, ids=[r["id"] for r in WITNESS])
def test_witness_decodes_and_round_trips(row: dict[str, Any]) -> None:
    r = WitnessResult.from_dict(row["result"])
    assert r.to_dict() == row["result"]  # an absent member stays absent
    want = row["expect"]
    assert r.unresolved == tuple(want["unresolved"])
    assert r.guard_error == want.get("guard_error")
    assert r.guard_truncated is want.get("guard_truncated", False)
    assert r.guard_warnings == tuple(want.get("guard_warnings", ()))
    assert r.uncovered_text == tuple(want.get("uncovered_text", ()))
    assert len(r.verdicts) == len(want["verdicts"])
    for v, w in zip(r.verdicts, want["verdicts"], strict=True):
        assert (v.evidence, v.identity, v.reason_code) == (w.get("evidence"), w.get("identity"), w.get("reason_code"))


@pytest.mark.parametrize("row", WITNESS, ids=[r["id"] for r in WITNESS])
def test_witness_through_the_wire(row: dict[str, Any]) -> None:
    with StubServer() as stub, Client(stub.endpoint) as c:
        stub.on("witness", row["result"])
        assert c.witness(text="t").to_dict() == row["result"]


# --- the wave-1 wire additions the stub and the client carry (review-response.md §3) ---


def test_reasserts_all_orders_by_id_and_falls_back_to_the_single_erratum() -> None:
    with StubServer() as stub, Client(stub.endpoint) as c:
        stub.add_erratum("the sky is green")
        stub.add_erratum("grass is blue")
        got = c.reasserts_all("the sky is green and grass is blue")
        assert [e.erratum_id for e in got] == ["E-0001", "E-0002"]
        assert c.reasserts("the sky is green and grass is blue") == got[0]
        assert c.reasserts_all("nothing") == ()
        stub.capabilities.remove("reasserts_all")  # an older daemon sends no `errata`
        assert [e.erratum_id for e in c.reasserts_all("the sky is green and grass is blue")] == ["E-0001"]
        assert c.reasserts_all("nothing") == ()


def test_errata_named_names_withdrawn_errata_and_is_empty_without_named() -> None:
    with StubServer() as stub, Client(stub.endpoint) as c:
        stub.add_erratum("one")
        stub.add_erratum("two")
        stub.withdraw("E-0001")
        assert [e.erratum_id for e in c.errata_named(["E-0002", "E-0001", "E-0009"])] == ["E-0001", "E-0002"]
        assert [e.erratum_id for e in c.errata().items] == ["E-0002"]
        assert stub.ops("errata")[0]["ids"] == ["E-0002", "E-0001", "E-0009"]
        stub.capabilities.remove("errata_named")
        assert c.errata_named(["E-0001"]) == ()
        with pytest.raises(WithsayError) as e:
            c.errata_named([f"E-{i:04d}" for i in range(65)])
        assert e.value.code == "bad_request"


def test_health_capabilities_and_a_refused_op() -> None:
    with StubServer() as stub, Client(stub.endpoint) as c:
        assert "min_evidence" in c.health()["capabilities"]
        stub.refuse("unlearn_scan")
        with pytest.raises(WithsayError) as e:
            c.scan_detailed(["x"])
        assert e.value.code == "unknown_op"  # never read as "no hits"


def test_witness_sends_min_evidence_and_tool_contracts() -> None:
    contract = {"effect": "write", "operations": ["refund"], "id_arg": "order_id"}
    with StubServer() as stub, Client(stub.endpoint) as c:
        c.witness(text="t", tools={"refund_order": contract, "read_order": "read"}, min_evidence="E2")
        p = stub.ops("witness")[0]
        assert p["tools"] == {"refund_order": contract, "read_order": "read"} and p["context"]["min_evidence"] == "E2"
        c.witness(text="t")
        assert "min_evidence" not in stub.ops("witness")[1]["context"]
        with pytest.raises(WithsayError) as e:
            c.witness(text="t", min_evidence="E9")
        assert e.value.code == "bad_request"


def test_stub_plan_binding_w5() -> None:
    sha = "a" * 64
    with StubServer() as stub, Client(stub.endpoint) as c:
        stub.enable_plan_binding()
        assert c.request("unlearn_plan", {})["binds_digest"] is True
        local = c.request("unlearn_apply", {"draft": "P-0001"})
        assert (local["mode"], local["plan_sha256"], "replayed" in local) == ("local", sha, False)
        a = c.request("unlearn_apply", {"draft": "P-0001", "expected_plan_sha256": sha, "operation_id": "op.1"})
        assert (a["mode"], "replayed" in a) == ("bound", False)
        assert c.request("unlearn_apply", {"draft": "P-0001", "operation_id": "op.1"})["replayed"] is True
        for params, code, text in [
            ({"draft": "P-9", "operation_id": "op.1"}, "invalid_state", "another draft"),
            ({"draft": "P-0001", "expected_plan_sha256": "b" * 64}, "invalid_state", "expected bbbbbbbbbbbb…"),
            ({"draft": "P-0001", "expected_plan_sha256": "xyz"}, "bad_request", "64"),
            ({"draft": "P-0001", "operation_id": "no spaces"}, "bad_request", "operation_id"),
        ]:
            with pytest.raises(WithsayError) as e:
                c.request("unlearn_apply", params)
            assert e.value.code == code and text in e.value.message
        stub.require_plan_digest = True
        with pytest.raises(WithsayError, match="require_plan_digest"):
            c.request("unlearn_apply", {"draft": "P-0001"})


def _script_delivery(stub: StubServer, reply: dict[str, Any]) -> None:
    def handler(_p: dict[str, Any]) -> dict[str, Any]:
        if "error" in reply:
            raise WithsayError(reply["error"]["code"], reply["error"]["message"])
        return reply

    stub.on("delivery_report", handler)


def _decoded(r: Any) -> dict[str, Any]:
    return {k: getattr(r, k) for k in ("receipt", "index", "reply", "outcome", "replayed", "recorded_as")}


@pytest.mark.parametrize("row", DELIVERY, ids=[r["id"] for r in DELIVERY])
def test_delivery_report_decodes(row: dict[str, Any]) -> None:
    from withsay import unlearn as U

    with StubServer() as stub, Client(stub.endpoint) as c:
        _script_delivery(stub, row["reply"])
        if "error" in row["expect"]:
            with pytest.raises(WithsayError) as e:
                U.delivery_report(c, "W-0042", "sha256:" + "0" * 64, "acted_on")
            assert e.value.code == row["expect"]["error"]
            return
        r = U.delivery_report(c, "W-0042", "sha256:" + "0" * 64, row["expect"]["outcome"])
        assert _decoded(r) == row["expect"]
        assert r.raw == row["reply"]  # held as received


@pytest.mark.parametrize("row", DELIVERY, ids=[r["id"] for r in DELIVERY])
async def test_async_delivery_report_decodes(row: dict[str, Any]) -> None:
    from withsay import unlearn as U

    with StubServer() as stub:
        _script_delivery(stub, row["reply"])
        c = AsyncClient(stub.endpoint)
        if "error" in row["expect"]:
            with pytest.raises(WithsayError) as e:
                await U.adelivery_report(c, "W-0042", "sha256:" + "0" * 64, "acted_on")
            assert e.value.code == row["expect"]["error"]
        else:
            r = await U.adelivery_report(c, "W-0042", "sha256:" + "0" * 64, row["expect"]["outcome"])
            assert _decoded(r) == row["expect"]
        await c.close()
