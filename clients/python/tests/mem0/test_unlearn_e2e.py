"""The Mem0 connector through `withsay.unlearn` against a real daemon (unlearn.md §16, T18 and T19). It fails, not
skips, without $WITHSAY_BIN (the `daemon` fixture asserts it), and stays red until the Python library and the daemon
have the withholding ops."""

from __future__ import annotations

from typing import TYPE_CHECKING

import pytest

from withsay import Client
from withsay.mem0 import Mem0Connector, WithsayStruck
from withsay.testing import Daemon
from withsay.unlearn import Subject, apply, plan, restore, scan

if TYPE_CHECKING:
    from tests.mem0.conftest import FakeMemory

FACT = "Per the memo we apply the 15% loyalty discount for Globex to this renewal."
MARKER = "15% loyalty discount for Globex"


def test_plan_apply_restore_through_the_connector(mem: FakeMemory, client: Client, daemon: Daemon) -> None:
    mid = mem.seed(FACT, {"source": "chat"})
    keep = mem.seed("The warehouse is closed on the first Monday of September.")
    c = Mem0Connector(mem, filters={"user_id": "u1"}, session=None, client=client)
    p = plan(client, Subject(id="globex-pricing", text=FACT, markers=[MARKER]), [c])
    assert [o["locator"] for o in p.acted if o["channel"] == c.channel] == [mid]
    applied = apply(client, p, [c])
    assert applied.status == "applied"
    assert mem.rows[mid]["memory"].startswith("[withheld W-") and mem.rows[keep]["memory"].startswith("The warehouse")
    assert len(scan(client, [FACT])) == 1  # the guard matches the subject, not the placeholder
    with pytest.raises(WithsayStruck) as refused:
        c.add(FACT)
    assert refused.value.withheld_id == applied.id
    restored = restore(client, applied.id, [c])
    assert restored.status == "restored"
    assert mem.rows[mid]["memory"] == FACT
    assert daemon.run("verify").returncode == 0
