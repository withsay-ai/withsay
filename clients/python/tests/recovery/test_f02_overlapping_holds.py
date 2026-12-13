"""F02 (framework review p.7): restoring one of two holds on the same text puts it back while the other still
applies."""

from __future__ import annotations

from collections.abc import Callable
from typing import Any

import pytest

from withsay import Client
from withsay.langgraph_store import LangGraphStoreConnector, WithsayStruck
from withsay.testing import Daemon
from withsay.unlearn import Restored, Subject, apply, plan, restore

NS = ("memories", "u1")
TAG = "globex-pricing@v1"
FACT = "Per the memo we apply the 15% loyalty discount for Globex to this renewal."
MARKER = "15% loyalty discount for Globex"
# The version is declared on each subject only. An item that stored it as `source_version` would be found by tag in the
# second plan, which would take over the first placeholder: restore then refuses as "changed", a different path.
VALUE: dict[str, Any] = {"data": {"text": FACT}}


def test_restore_does_not_return_text_another_hold_covers(store: Any, client: Client, daemon: Daemon) -> None:
    c = _connector(store, client)

    def hold(label: str) -> tuple[str, list[str]]:
        subject = Subject(id=label, text=FACT, markers=[MARKER], tags=[TAG], scope="local")
        p = plan(client, subject, [c], recovery=True)
        applied = apply(client, p, [c])
        if applied.status != "applied":
            pytest.fail(f"premise: {label} was not applied: {applied}")
        return applied.id, [o["locator"] for o in p.acted if o["channel"] == c.channel]

    store.put(NS, "k1", VALUE)
    first, first_items = hold("globex-pricing")
    store.put(NS, "k2", VALUE)  # the second copy, through the raw store
    second, second_items = hold("globex-renewal")
    if (first_items, second_items) != (["memories.u1/k1"], ["memories.u1/k2"]) or first == second:
        pytest.fail(f"premise: each hold covers one item: {first} {first_items}, {second} {second_items}")

    restored = restore(client, first, [c])

    at_k1 = store.get(NS, "k1").value["data"]["text"]
    try:
        c.put(NS, "k3", VALUE)
        refused_by = None
    except WithsayStruck as e:
        refused_by = e.withheld_id
    if refused_by != second or daemon.run("verify").returncode != 0:
        pytest.fail(f"premise: the guard refuses the text under {second} (got {refused_by}), and the ledger verifies")
    assert at_k1 != FACT, (
        f"restore of {first} said {restored.status!r} and k1 now reads {at_k1!r}; put of that text is still refused "
        f"under {refused_by}"
    )


def _connector(store: Any, client: Client) -> Any:
    if "restore_coverage" not in client.capabilities():
        pytest.skip("this daemon has no restore_coverage (unlearn.md §21.2)")
    return LangGraphStoreConnector(store, namespace=NS, text_key="data.text", session=None, client=client)


def _hold(client: Client, c: Any, label: str) -> str:
    p = plan(client, Subject(id=label, text=FACT, markers=[MARKER], scope="local"), [c], recovery=True)
    applied = apply(client, p, [c])
    assert applied.status == "applied", applied
    return applied.id


def _two_holds(store: Any, client: Client) -> tuple[Any, dict[str, str], list[str]]:
    """Hold `a` on k1 and hold `b` on k2, the same text twice; `calls` records what the connector is asked to put
    back."""
    c = _connector(store, client)
    store.put(NS, "k1", VALUE)
    held = {"k1": _hold(client, c, "globex-pricing")}
    store.put(NS, "k2", VALUE)
    held["k2"] = _hold(client, c, "globex-renewal")
    calls: list[str] = []
    put_back = c.restore

    def recording(action: Any, original: Any) -> Any:
        calls.append(action.locator)
        return put_back(action, original)

    c.restore = recording
    return c, held, calls


def _text(store: Any, key: str) -> str:
    return str(store.get(NS, key).value["data"]["text"])


def _withheld(result: Restored) -> list[tuple[int, list[str]]]:
    return [(int(a["n"]), list(a["by"])) for a in result.still_withheld]


@pytest.mark.parametrize("first, other", [("k1", "k2"), ("k2", "k1")], ids=["a_then_b", "b_then_a"])
def test_both_release_orders(store: Any, client: Client, first: str, other: str) -> None:
    c, held, calls = _two_holds(store, client)
    value = store.get(NS, first).value
    store.put(NS, first, {**value, "reviewed_by": "dana"})  # an edit that is not the withheld text

    one = restore(client, held[first], [c])
    ((n, by),) = _withheld(one)
    assert by == [held[other]]
    assert (one.status, one.acted, calls) == ("released", (), [])  # nothing put back, the connector not called
    assert [a["state"] for a in one.looked_at] == ["still_withheld"]
    assert FACT not in (_text(store, "k1"), _text(store, "k2"))

    two = restore(client, held[other], [c])
    assert (two.status, two.still_withheld, _text(store, other)) == ("restored", (), FACT)
    assert [dict(e) for e in two.now_eligible] == [{"id": held[first], "n": [n]}]
    assert _text(store, first) != FACT

    again = restore(client, held[first], [c])
    assert (again.status, again.still_withheld, _text(store, first)) == ("restored", (), FACT)
    assert store.get(NS, first).value["reviewed_by"] == "dana"


def test_dry_run_and_release_only(store: Any, client: Client) -> None:
    c, held, calls = _two_holds(store, client)

    dry = restore(client, held["k1"], [c], dry_run=True)
    assert [a["state"] for a in dry.looked_at] == ["would_stay_withheld"]
    assert dry.acted == ()

    assert restore(client, held["k1"], [c]).status == "released"
    released = restore(client, held["k2"], [c], release_only=True)
    assert [e["id"] for e in released.now_eligible] == [held["k1"]]
    assert calls == [] and FACT not in (_text(store, "k1"), _text(store, "k2"))

    # A plain restore works after release_only, for the hold that was released and for the one it uncovered.
    one = restore(client, held["k2"], [c])
    # The daemon keeps the status `released` for a hold ended with release_only, though the text is put back.
    assert (one.status, [a["state"] for a in one.acted]) == ("released", ["restored"])
    again = restore(client, held["k1"], [c])
    assert (again.status, again.still_withheld) == ("restored", ())
    assert (_text(store, "k1"), _text(store, "k2")) == (FACT, FACT)


def test_hold_declared_before_the_report_is_named(store: Any, client: Client) -> None:
    c = _connector(store, client)
    store.put(NS, "k1", VALUE)
    first = _hold(client, c, "globex-pricing")
    put_back: Callable[[Any, Any], Any] = c.restore
    late: list[str] = []

    def racing(action: Any, original: Any) -> Any:
        p = plan(client, Subject(id="late", text=FACT, markers=[MARKER], scope="local"), [], recovery=True)
        late.append(apply(client, p, []).id)
        return put_back(action, original)

    c.restore = racing
    result = restore(client, first, [c])
    assert [a["covered_by"] for a in result.acted] == [late]
    assert result.needs_attention and late[0] in result.needs_attention[0]
