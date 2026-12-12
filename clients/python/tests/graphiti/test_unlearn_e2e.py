"""The Graphiti connector through `withsay.unlearn` against a real daemon (unlearn.md §16, T18 and T19). It fails, not
skips, without $WITHSAY_BIN, and stays red until the Python library and the daemon have the withholding ops."""

from __future__ import annotations

from types import SimpleNamespace
from typing import TYPE_CHECKING

import pytest

from withsay import AsyncClient
from withsay.graphiti import GraphitiConnector, WithsayStruck
from withsay.testing import Daemon
from withsay.unlearn import Subject, aapply, aplan, arestore

if TYPE_CHECKING:
    from tests.graphiti.conftest import FakeGraphiti

FACT = "Per the memo we apply the 15% loyalty discount for Globex to this renewal."
MARKER = "15% loyalty discount for Globex"


async def test_plan_apply_restore_through_the_connector(
    graphiti: FakeGraphiti, aclient: AsyncClient, daemon: Daemon
) -> None:
    edge = graphiti.seed(FACT, source="chat")
    other = graphiti.seed("The warehouse is closed on the first Monday of September.")
    c = GraphitiConnector(graphiti, group_ids=["g1"], session=None, client=aclient)
    p = await aplan(aclient, Subject(id="globex-pricing", text=FACT, markers=[MARKER]), [c])  # type: ignore[list-item]  # the Connector protocol types sync methods
    assert [o["locator"] for o in p.acted if o["channel"] == c.channel] == [edge.uuid]
    applied = await aapply(aclient, p, [c])  # type: ignore[list-item]  # the Connector protocol types sync methods
    assert applied.status == "applied"
    assert graphiti.driver.props[edge.uuid]["fact"].startswith("[withheld W-")
    assert graphiti.driver.props[other.uuid]["fact"].startswith("The warehouse")
    with pytest.raises(WithsayStruck) as refused:
        await c.add_triplet("a", SimpleNamespace(fact=FACT), "b")
    assert refused.value.withheld_id == applied.id
    assert (await arestore(aclient, applied.id, [c])).status == "restored"  # type: ignore[list-item]  # the Connector protocol types sync methods
    assert graphiti.driver.props[edge.uuid]["fact"] == FACT and graphiti.driver.props[edge.uuid]["source"] == "chat"
    assert daemon.run("verify").returncode == 0
