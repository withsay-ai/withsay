"""F02 (framework review p.7): restoring one of two holds on the same text puts it back while the other still
applies."""

from __future__ import annotations

from typing import Any

import pytest

from withsay import Client
from withsay.langgraph_store import LangGraphStoreConnector, WithsayStruck
from withsay.testing import Daemon
from withsay.unlearn import Subject, apply, plan, restore

NS = ("memories", "u1")
TAG = "globex-pricing@v1"
FACT = "Per the memo we apply the 15% loyalty discount for Globex to this renewal."
MARKER = "15% loyalty discount for Globex"
# The version is declared on each subject only. An item that stored it as `source_version` would be found by tag in the
# second plan, which would take over the first placeholder: restore then refuses as "changed", a different path.
VALUE: dict[str, Any] = {"data": {"text": FACT}}


@pytest.mark.xfail(strict=True, raises=AssertionError, reason="F02, framework review p.7")
def test_restore_does_not_return_text_another_hold_covers(store: Any, client: Client, daemon: Daemon) -> None:
    c = LangGraphStoreConnector(store, namespace=NS, text_key="data.text", session=None, client=client)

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
