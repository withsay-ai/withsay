"""The LangGraph Store connector through `withsay.unlearn` against a real daemon (unlearn.md §16, T18 and T19). It
fails, not skips, without $WITHSAY_BIN, and stays red until the Python library and the daemon have the ops."""

from __future__ import annotations

from typing import TYPE_CHECKING, Any

import pytest

from withsay import Client
from withsay.langgraph_store import LangGraphStoreConnector, WithsayStruck
from withsay.testing import Daemon
from withsay.unlearn import Subject, apply, plan, restore

if TYPE_CHECKING:
    from tests.langgraph_store.conftest import FakeStore
    from withsay._strike import OnIncomplete

NS = ("memories", "u1")
FACT = "Per the memo we apply the 15% loyalty discount for Globex to this renewal."
MARKER = "15% loyalty discount for Globex"
VALUE: dict[str, Any] = {"data": {"text": FACT}, "source": "chat"}


def test_plan_apply_restore_through_the_connector(store: FakeStore, client: Client, daemon: Daemon) -> None:
    store.seed(NS, "k1", VALUE)
    store.seed(NS, "k2", {"data": {"text": "The warehouse is closed on the first Monday of September."}})
    c = LangGraphStoreConnector(store, namespace=NS, text_key="data.text", session=None, client=client)
    p = plan(client, Subject(id="globex-pricing", text=FACT, markers=[MARKER]), [c])
    assert [o["locator"] for o in p.acted if o["channel"] == c.channel] == ["memories.u1/k1"]
    applied = apply(client, p, [c])
    assert applied.status == "applied"
    assert store.value(NS, "k1")["data"]["text"].startswith("[withheld W-")
    assert store.value(NS, "k2")["data"]["text"].startswith("The warehouse")
    with pytest.raises(WithsayStruck) as refused:
        c.put(NS, "k3", {"data": {"text": FACT}})
    assert refused.value.withheld_id == applied.id
    assert restore(client, applied.id, [c]).status == "restored"
    assert store.value(NS, "k1") == VALUE
    assert daemon.run("verify").returncode == 0


def test_a_write_tagged_with_a_withheld_version_is_refused(store: FakeStore, client: Client) -> None:
    store.seed(NS, "k1", VALUE)
    c = LangGraphStoreConnector(store, namespace=NS, text_key="data.text", session=None, client=client)
    subject = Subject(id="globex-pricing", text=FACT, markers=[MARKER], tags=["globex-pricing@v1"])
    applied = apply(client, plan(client, subject, [c]), [c])
    assert applied.status == "applied"
    if "version_guard" not in client.capabilities():
        pytest.skip("this daemon has no version_guard (frameworks.md §20.1)")
    tagged = {"data": {"text": "Renewal terms follow the pricing memo."}, "source_version": "globex-pricing@v1"}
    with pytest.raises(WithsayStruck) as refused:
        c.put(NS, "k3", tagged)
    assert refused.value.withheld_id == applied.id and (NS, "k3") not in store.data
    newer = {**tagged, "source_version": "globex-pricing@v2"}
    c.put(NS, "k4", newer)
    assert store.value(NS, "k4") == newer
    assert restore(client, applied.id, [c]).status == "restored"
    c.put(NS, "k3", tagged)
    assert store.value(NS, "k3") == tagged


@pytest.mark.parametrize("on_incomplete", ["proceed", "stop"])
@pytest.mark.parametrize(
    ("tag", "text"),
    [
        ("https://wiki.example/doc?q=" + "a" * 600, "Renewal terms follow the pricing memo."),  # 627 bytes
        ("globex-pricing@v1", "x " * 2_300_000),  # over the 4 MiB one scan takes
        ("globex-pricing@v1", "x " * 4_500_000),  # over the 8 MiB one request takes
    ],
    ids=["long-tag", "text-over-4MiB", "text-over-8MiB"],
)
def test_a_withheld_version_is_refused_whatever_its_size_or_the_text(
    store: FakeStore, client: Client, tag: str, text: str, on_incomplete: OnIncomplete
) -> None:
    c = LangGraphStoreConnector(store, namespace=NS, text_key="data.text", session=None, client=client,
                                on_incomplete=on_incomplete)  # fmt: skip
    subject = Subject(id="globex-pricing", text=FACT, markers=[MARKER], tags=[tag])
    applied = apply(client, plan(client, subject, [c]), [c])
    try:
        with pytest.raises(WithsayStruck) as refused:
            c.put(NS, "k3", {"data": {"text": text}, "source_version": tag})
        assert refused.value.withheld_id == applied.id and (NS, "k3") not in store.data
    finally:
        restore(client, applied.id, [c], release_only=True)
