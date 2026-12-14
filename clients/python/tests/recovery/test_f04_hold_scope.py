"""F04 (framework review p.9): a hold matches across the whole ledger root. This is a control: it passes today and
pins the root-wide rule that a hold with no declared scope keeps (§21.3)."""

from __future__ import annotations

from typing import Any

from withsay import Client
from withsay.langgraph_store import LangGraphStoreConnector, WithsayStruck
from withsay.testing import Daemon
from withsay.unlearn import Subject, apply, plan

NS_A, NS_B = ("memories", "tenant-a"), ("memories", "tenant-b")
TAG = "globex-pricing@v1"
FACT = "Per the memo we apply the 15% loyalty discount for Globex to this renewal."
OTHER = "The warehouse is closed on the first Monday of September."
WRITES: dict[str, dict[str, Any]] = {
    "literal": {"data": {"text": FACT}},
    "version-only": {"data": {"text": "Renewal terms follow the pricing memo."}, "source_version": TAG},
    "metadata-only": {"source_version": TAG},
    "unrelated": {"data": {"text": OTHER}},
}


def test_control_a_hold_is_root_wide(store: Any, client: Client, daemon: Daemon) -> None:
    assert "version_guard" in client.capabilities()
    a, b = (
        LangGraphStoreConnector(store, namespace=ns, text_key="data.text", session=session, client=client, name=name)
        for ns, session, name in ((NS_A, "session-a", "tenant-a"), (NS_B, "session-b", "tenant-b"))
    )
    store.put(NS_A, "k1", {"data": {"text": FACT}, "source_version": TAG})
    subject = Subject(id="globex-pricing", text=FACT, markers=["15% loyalty discount for Globex"], tags=[TAG])
    applied = apply(client, plan(client, subject, [a]), [a])  # only tenant A's connector takes part
    assert applied.status == "applied"

    matrix = {}
    for connector, ns in ((a, NS_A), (b, NS_B)):
        for kind, value in WRITES.items():
            try:
                connector.put(ns, kind, value)
                matrix[ns[1], kind] = "admitted"
            except WithsayStruck as e:
                matrix[ns[1], kind] = "refused" if e.withheld_id == applied.id else f"refused by {e.withheld_id}"
            assert (store.get(ns, kind) is None) == (matrix[ns[1], kind] != "admitted")
    assert matrix == {
        (tenant, kind): "admitted" if kind == "unrelated" else "refused"
        for tenant in ("tenant-a", "tenant-b")
        for kind in WRITES
    }
    assert daemon.run("verify").returncode == 0
